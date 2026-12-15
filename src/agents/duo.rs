//! 공동 개발: Claude와 Codex가 각자 대화를 이어 가며 서로에게 편지를 보낸다.
//!
//! 한 차례에 한 AI만 일한다. 차례가 끝나면 그 답을 상대에게 전달하고 상대를 깨운다.
//! 두 AI는 작업판 파일 하나를 같이 고치며, 멈출 조건은 OCM이 확인한다.

use super::*;
use crate::{
    store::{ModelChoice, TaskRule, task_name, task_rule},
    usage::{self, Limits},
};
use std::{cell::Cell, sync::Mutex};

/// 실행 중인 공동 개발에 화면 쪽에서 건네는 것.
pub struct Duo {
    /// 사용자가 중간에 끼어들어 쓴 말. 다음 차례에 전달한다.
    pub notes: Arc<Mutex<Vec<String>>>,
    /// 사용자가 "지금 보내기"를 누르면 켜진다. 지금 차례를 끊고 같은 AI가 그 말을 바로 받는다.
    pub cut: Arc<AtomicBool>,
    pub claude_limits: Limits,
}

#[derive(Debug, PartialEq)]
struct Next {
    to: String,
    kind: String,
    status: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Control {
    next: String,
    kind: String,
    status: String,
}

/// 저장된 값이나 AI가 쓴 값을 두 AI 중 하나로 맞춘다.
fn agent_id(name: &str) -> &'static str {
    if name == "codex" { "codex" } else { "claude" }
}

/// AI에게 보내는 글에서 쓰는 이름. 방의 별명은 화면에만 쓴다.
fn label(agent: &str) -> &'static str {
    if agent == "codex" { "Codex" } else { "Claude" }
}

fn label_of(from: &str) -> &'static str {
    if from == "user" { tr("사용자", "User") } else { label(from) }
}

fn peer(agent: &str) -> &'static str {
    if agent == "codex" { "claude" } else { "codex" }
}

/// 새 대화에서 한 번만 처리하고 끝내는 작업. 긴 대화를 값싼 모델에 다시 읽히지 않는다.
fn one_shot(kind: &str) -> bool {
    matches!(kind, "image" | "copy")
}

/// 저장된 값을 다시 쓸 수 있는 대화도 이보다 길면 새 대화로 옮긴다. (토큰)
/// 도구를 한 번 쓸 때마다 대화 전체를 다시 보내므로, 길수록 모든 걸음이 비싸진다.
const LONG: u64 = 150_000;
/// 모델이 바뀌었거나 오래 쉬어 처음부터 다시 읽어야 하는 대화는 이보다 길면 옮긴다.
/// 도구 설명과 지침만으로도 새 대화가 4~5만 토큰에서 시작하므로, 그보다 넉넉히 커야 이득이 있다.
const LONG_UNCACHED: u64 = 90_000;
/// 한 차례 안에서 대화가 이 크기를 넘으면 CLI가 앞부분을 요약한다.
const COMPACT: u64 = 200_000;
/// 두 회사 모두 저장된 대화를 길어야 한 시간쯤 지니고 있다.
const CACHE_MINUTES: i64 = 55;

/// Claude 모델의 백만 토큰당 API 가격: (기본 입력, 캐시 읽기, 출력). 2026년 12월 공개 가격.
fn price(model: &str) -> Option<(f64, f64, f64)> {
    Some(match model {
        "claude-fable-5-2" => (8.0, 0.20, 40.0),
        "claude-opus-5-5" => (4.0, 0.20, 20.0),
        "claude-sonnet-5-5" => (2.0, 0.10, 10.0),
        "claude-haiku-5-5" => (0.10, 0.01, 0.50),
        _ => return None,
    })
}

/// 추론 수준에 따른 출력량의 대략적인 배수(높음 = 1).
fn effort_output(effort: Option<&str>) -> f64 {
    match effort {
        Some("minimal" | "low") => 0.5,
        Some("medium") => 0.75,
        Some("xhigh") => 1.5,
        Some("max" | "ultra") => 2.0,
        _ => 1.0,
    }
}

/// 호출 한 번의 평균 출력(이 PC의 Claude 기록에서 잰 값, 토큰).
const CALL_OUTPUT: f64 = 1_000.0;
/// 지난 차례 기록이 없을 때 가정하는 한 차례의 호출 수.
const DEFAULT_CALLS: f64 = 8.0;

/// 이어 쓰는 대화에서 모델이나 추론 수준을 바꾸면 캐시를 버리고 대화를 새로 읽어야 한다.
/// 더 싼 쪽으로 바꿔 아끼는 값이 그 비용보다 작으면 바로 앞의 설정을 그대로 쓴다.
/// AI에게 묻지 않고 가격과 대화 크기로만 계산하므로 사용량이 들지 않는다.
/// 가격을 아는 Claude만 판단하고, 더 좋은 모델로 올리는 것은 품질을 위한 것이라 막지 않는다.
fn keep_previous(room: &store::Room, agent: &str, planned: &store::TaskModel, now: chrono::DateTime<chrono::Utc>) -> Option<store::TaskModel> {
    if agent != "claude" {
        return None;
    }
    let main = |message: &&Message| {
        message.from == agent
            && message.work.as_deref().is_some_and(|work| {
                !["image", "copy"].iter().any(|kind| work.split(" · ").next() == Some(task_name(kind)))
            })
    };
    let last = room.messages.iter().rev().find(main)?;
    let mut parts = last.work.as_deref()?.split(" · ").skip(1);
    let model = parts.next()?.to_owned();
    let effort = parts.next().map(str::to_owned);
    let previous = store::TaskModel { model: Some(model.clone()), effort: effort.clone() };
    if &previous == planned {
        return None;
    }
    let (old, new) = (price(&model)?, price(planned.model.as_deref()?)?);
    let (old_out, new_out) = (effort_output(effort.as_deref()), effort_output(planned.effort.as_deref()));
    if new.0 > old.0 || (new.0 == old.0 && new_out > old_out) {
        return None;
    }
    if !cached(room, agent, Some(&model), now) {
        return None;
    }
    let size = room.context.get(agent)?[0] as f64;
    // 지난 차례들의 도구 사용 횟수로 이번 차례의 호출 수를 어림한다.
    let recent: Vec<f64> = room.messages.iter().rev().filter(main).take(5).map(|message| message.steps.len() as f64 + 1.0).collect();
    let calls = if recent.is_empty() { DEFAULT_CALLS } else { recent.iter().sum::<f64>() / recent.len() as f64 };
    // 1시간 캐시에 처음 쓰는 값은 기본 입력의 2배다.
    let switch = size * new.0 * 2.0 / 1e6;
    let saved = size * (old.1 - new.1) / 1e6 + CALL_OUTPUT * (old.2 * old_out - new.2 * new_out) / 1e6;
    (switch > saved * calls).then_some(previous)
}

/// 이 AI가 바로 앞에 쓴 모델과 때를 보아, 저장된 대화를 다시 쓸 수 있는지 가늠한다.
fn cached(room: &store::Room, agent: &str, model: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    const EFFORTS: [&str; 7] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];
    let last = room.messages.iter().rev().find(|message| {
        message.from == agent
            && match message.work.as_deref() {
                // 그림과 문구는 따로 연 대화에서 했다.
                Some(work) => !["image", "copy"].iter().any(|kind| work.split(" · ").next() == Some(task_name(kind))),
                None => agent == "claude",
            }
    });
    let Some(last) = last else { return false };
    let same = match last.work.as_deref() {
        Some(work) => {
            let mut used = work.split(" · ").skip(1);
            match model {
                Some(model) => used.any(|word| word == model),
                None => used.all(|word| EFFORTS.contains(&word)),
            }
        }
        None => room.models.claude_model.as_deref() == model,
    };
    same && chrono::DateTime::parse_from_rfc3339(&last.time)
        .is_ok_and(|time| now.signed_duration_since(time).num_minutes() < CACHE_MINUTES)
}

/// 답에서 본문과 다음 차례를 나눈다. 형식이 틀리면 상대에게 이어서 넘긴다.
fn parse(text: &str, from: &str) -> (String, Next) {
    let fallback = Next {
        to: peer(from).into(),
        kind: "code".into(),
        status: "continue".into(),
    };
    let Some((body, control)) = text.rsplit_once(START) else {
        return (text.trim().into(), fallback);
    };
    let control = control.split(END).next().unwrap_or_default().trim();
    let Ok(control) = serde_json::from_str::<Control>(control) else {
        return (body.trim().into(), fallback);
    };
    let to = if ["claude", "codex"].contains(&control.next.as_str()) {
        control.next
    } else {
        fallback.to
    };
    let kind = if store::tasks().iter().any(|(id, _, _)| *id == control.kind) {
        control.kind
    } else {
        fallback.kind
    };
    let status = if ["done", "ask"].contains(&control.status.as_str()) {
        control.status
    } else {
        fallback.status
    };
    (body.trim().into(), Next { to, kind, status })
}

/// 남은 양이 기준보다 적은 한도. (이름, 남은 비율)
fn low(limits: &Limits, floor: u32, now: i64) -> Option<(&'static str, f32)> {
    if floor == 0 {
        return None;
    }
    [(tr("5시간 한도", "5-hour limit"), limits.short), (tr("주간 한도", "weekly limit"), limits.week)]
        .into_iter()
        .filter_map(|(name, window)| Some((name, window?.remaining(now)?)))
        .find(|(_, left)| *left < floor as f32)
}

/// 사용량이 모자란 쪽이 있으면 멈출 이유를 돌려준다.
fn shortage(claude: &Mutex<Limits>, floor: u32) -> Option<String> {
    claude_shortage(claude, floor).or_else(|| {
        usage::codex().and_then(|limits| describe("Codex", &limits, floor))
    })
}

/// 실행 중에 받은 값만 보므로 자주 불러도 된다.
fn claude_shortage(claude: &Mutex<Limits>, floor: u32) -> Option<String> {
    let limits = claude.lock().ok()?;
    describe("Claude", &limits, floor)
}

fn describe(name: &str, limits: &Limits, floor: u32) -> Option<String> {
    let (window, left) = low(limits, floor, chrono::Utc::now().timestamp())?;
    Some(trf!(
        "{name}의 {window}가 {left:.0}% 남아 공동 개발을 멈췄습니다. 설정한 기준은 {floor}%입니다.", "Joint development stopped because {name} has {left:.0}% of its {window} left. Your floor is {floor}%."
    ))
}

fn git(cwd: &Path, index: Option<&Path>, args: &[&str]) -> Result<String> {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .args(["-c", "user.name=OCM", "-c", "user.email=ocm@localhost"])
        .args(args)
        .stdin(Stdio::null());
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = quiet(&mut command).output()?;
    if !output.status.success() {
        return Err(shorten(&String::from_utf8_lossy(&output.stderr), 400).into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}

/// 새로 생긴 파일이 이보다 크면 되돌리기 지점을 만들지 않는다.
const SNAPSHOT_LIMIT: u64 = 300 * 1024 * 1024;

/// 지금 파일 상태를 `refs/ocm/…`에 남긴다. 브랜치와 스테이징 영역은 건드리지 않는다.
fn snapshot(cwd: &Path, name: &str, note: &str) -> Result<String> {
    let folder = PathBuf::from(git(cwd, None, &["rev-parse", "--absolute-git-dir"])?);
    let fresh = git(cwd, None, &["ls-files", "-o", "--exclude-standard", "-z"])?;
    let size: u64 = fresh
        .split('\0')
        .filter(|path| !path.is_empty())
        .filter_map(|path| fs::metadata(cwd.join(path)).ok())
        .map(|data| data.len())
        .sum();
    if size > SNAPSHOT_LIMIT {
        return Err(tr("Git에 없는 새 파일이 300MB를 넘습니다.", "New files not yet in Git exceed 300 MB.").into());
    }
    let index = folder.join(format!("ocm-index-{}", store::id()));
    let real = folder.join("index");
    if real.is_file() {
        fs::copy(&real, &index)?;
    }
    let saved = (|| {
        git(cwd, Some(&index), &["add", "-A", "--", "."])?;
        let tree = git(cwd, Some(&index), &["write-tree"])?;
        let commit = match git(cwd, None, &["rev-parse", "--verify", "-q", "HEAD"]) {
            Ok(head) => git(cwd, None, &["commit-tree", &tree, "-p", &head, "-m", note])?,
            Err(_) => git(cwd, None, &["commit-tree", &tree, "-m", note])?,
        };
        git(
            cwd,
            None,
            &["update-ref", &format!("refs/ocm/{name}"), &commit],
        )?;
        Ok(shorten(&commit, 8))
    })();
    let _ = fs::remove_file(&index);
    saved
}

/// 완료 확인 명령을 실행한다. (성공 여부, 출력 끝부분)
fn check(cwd: &Path, line: &str, stop: &AtomicBool) -> Result<(bool, String)> {
    let mut command = platform::shell(line);
    command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in host_markers() {
        command.env_remove(name);
    }
    let mut child = quiet(&mut command).spawn()?;
    let (send, lines) = mpsc::channel();
    read_pipe(child.stdout.take().expect("stdout"), true, send.clone());
    read_pipe(child.stderr.take().expect("stderr"), false, send);
    let until = Instant::now() + Duration::from_secs(600);
    let mut output = String::new();
    let mut status = None;
    loop {
        if stop.load(Ordering::Acquire) {
            interrupt(&mut child);
            return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
        }
        if Instant::now() > until {
            interrupt(&mut child);
            output.push_str(tr("\n확인 명령이 10분 안에 끝나지 않아 멈췄습니다.", "\nThe check command did not finish within 10 minutes, so it was stopped."));
            status = None;
            break;
        }
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok((_, line)) => {
                output.push_str(&line);
                output.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if status.is_none() {
                    status = Some(child.wait()?);
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if status.is_some() {
                    break;
                }
                status = child.try_wait()?;
            }
        }
    }
    let skip = output.chars().count().saturating_sub(4000);
    Ok((
        status.is_some_and(|status| status.success()),
        output.chars().skip(skip).collect(),
    ))
}

fn board_text() -> &'static str {
    tr("# 공동 작업판

Claude와 Codex가 같이 고치는 파일입니다.

## 목표

## 완료 조건

## 할 일 (담당)

## 지금 맡은 파일 (담당)

## 끝난 일

## 정한 것과 이유
", "# Joint board

Claude and Codex edit this file together.

## Goal

## Completion criteria

## To do (owner)

## Files in progress (owner)

## Finished

## Decisions and reasons
")
}

/// 한 차례의 결과. 바깥쪽 오류는 실패, `Halted`는 정해 둔 조건으로 멈춘 것이다.
enum Turn {
    Answer(String, Option<String>),
    Halted(String),
    /// 사용자가 지금 보내기로 끊었다.
    Cut,
}

impl Job {
    fn duo_rules(&self, me: &str, board: &Path) -> String {
        let other = peer(me);
        let line = self.room.duo.check.trim();
        let mut kinds = String::new();
        for (id, name, about) in store::tasks() {
            let owner = match task_rule(&self.tasks, id).owner.as_str() {
                "claude" => tr("Claude 담당", "Claude"),
                "codex" => tr("Codex 담당", "Codex"),
                _ => tr("둘이 정함", "you two decide"),
            };
            kinds.push_str(&format!("- {id}: {name}({about}) · {owner}\n"));
        }
        let tools = tools();
        let finish = if line.is_empty() {
            tr("완료 조건은 작업판에 확인할 수 있는 문장으로 적습니다.", "Write the completion criteria on the board as statements that can be checked.").to_owned()
        } else {
            trf!(
                "둘 다 done이라고 하고, OCM이 실행한 `{line}` 명령도 성공해야 완료로 인정합니다.", "Work counts as done only when both say done and the command `{line}` run by OCM succeeds."
            )
        };
        trf!(
            "당신은 {me_name}입니다. {other_name}와 동료로서 한 프로젝트를 같이 만듭니다. 어느 쪽도 상사가 아닙니다. 두 AI의 편지는 사용자가 OCM 채팅방에서 봅니다.

일하는 방식
- 한 번에 한 명만 일합니다. 당신의 최종 답은 그대로 상대에게 가는 편지가 됩니다.
- 이번 차례에 할 수 있는 일을 직접 끝낸 뒤 편지를 쓰세요. 계획만 적고 넘기지 마세요.
- 편지에는 무엇을 했고 어떻게 확인했는지, 남은 문제, 상대가 할 일과 그 이유를 적습니다. 한국어로 짧게 씁니다.
- 상대의 말을 그대로 믿지 말고 파일을 열어 확인하세요. 틀렸거나 더 나은 방법이 있으면 근거를 들어 반대하세요. 칭찬과 인사는 생략합니다.
- 각자 잘하는 일을 맡으세요. 상대가 맡은 파일은 작업판에서 넘겨받은 뒤에 고칩니다.
- 작업판은 {board:?}입니다. 시작할 때 읽고, 끝날 때 할 일, 담당, 끝난 일을 고치세요.
- 대화가 길어지면 사용량을 아끼려고 새 대화로 옮깁니다. 나중에 알아야 할 결정, 이유, 중요한 파일 위치는 작업판에 짧게 남기세요.
- 큰 파일과 긴 출력은 필요한 부분만 읽으세요.
- Git 커밋과 푸시, 폴더 삭제, 외부 전송은 하지 않습니다. 필요하면 ask로 사용자에게 물으세요.
- {finish}
- {tools}

작업 종류(kind). 종류에 따라 OCM이 모델과 추론 수준을 고르므로 정확히 고르세요.
{kinds}image와 copy는 새 대화에서 따로 처리되고 결과만 돌아옵니다. 편지에 필요한 내용을 빠짐없이 적으세요.

편지 맨 끝에는 항상 아래 형식을 붙입니다.
{START}
{{\"next\":\"{other}\",\"kind\":\"review\",\"status\":\"continue\"}}
{END}
- next: 다음에 일할 AI(claude 또는 codex). 보통 상대입니다.
- kind: 다음 차례의 작업 종류.
- status: continue(계속), done(완료 조건을 모두 확인함), ask(사용자가 정해 줘야 진행할 수 있음).", "You are {me_name}. You are building one project together with {other_name} as peers. Neither of you is the boss. The user reads your letters to each other in an OCM chat.

How you work
- Only one of you works at a time. Your final reply goes to your partner as a letter, exactly as written.
- Finish what you can do this turn before writing the letter. Do not hand over with only a plan.
- In the letter, say what you did and how you checked it, what problems remain, what your partner should do and why. Keep it short and write in the language of the user's request.
- Do not take your partner's word for it; open the files and check. If something is wrong or there is a better way, disagree and give your reasons. Skip praise and greetings.
- Each of you takes the work you are good at. Edit files your partner has taken only after they are handed over on the board.
- The board is {board:?}. Read it when you start, and update the to-do list, owners and finished work when you end.
- Long conversations are moved to a new one to save usage. Keep decisions, their reasons and important file locations on the board, briefly.
- Read only the parts you need of large files and long output.
- Do not commit or push with Git, delete folders or send anything outside. If that is needed, ask the user with ask.
- {finish}
- {tools}

Task kind (kind). OCM picks the model and effort from it, so choose carefully.
{kinds}image and copy run in a separate new conversation and only the result comes back. Put everything needed in the letter.

Always end the letter with this block.
{START}
{{\"next\":\"{other}\",\"kind\":\"review\",\"status\":\"continue\"}}
{END}
- next: the AI that works next (claude or codex). Usually your partner.
- kind: the kind of task for the next turn.
- status: continue, done (you checked every completion criterion), ask (the user must decide before work can go on).",
            me_name = label(me),
            other_name = label(other),
        )
    }

    fn system(&mut self, text: impl Into<String>) {
        self.add(Message::new("system", text));
        let _ = self.tx.send(Event::Stored(Box::new(self.room.clone())));
    }

    /// 이어 쓰면 비싼 대화이면 접어 두고 참을 돌려준다. 다음 차례는 새 대화에서 시작한다.
    fn renew(&mut self, now: &str, model: Option<&str>) -> bool {
        let (known, used) = if now == "codex" {
            let known = self.room.codex_main.clone();
            let used = known.as_deref().and_then(usage::codex_context);
            (known, used)
        } else {
            (self.room.session_id.clone(), self.room.context.get("claude").copied())
        };
        let (Some(old), Some([used, _])) = (known, used) else {
            return false;
        };
        let warm = cached(&self.room, now, model, chrono::Utc::now());
        if used <= if warm { LONG } else { LONG_UNCACHED } {
            return false;
        }
        self.room.context.remove(now);
        if now == "codex" {
            self.room.codex_main = None;
            let codex = self.agents.iter().find(|agent| agent.id == "codex").cloned();
            // OCM이 만든 대화만 정리한다.
            if let Some(codex) = codex.filter(|_| self.room.codex_sessions.contains(&old)) {
                self.put_away(&codex, &old);
            }
        } else {
            self.room.session_id = None;
        }
        self.system(trf!(
            "사용량을 아끼려고 {}의 대화({}천 토큰)를 접고 새 대화로 이어 갑니다. 작업판과 최근 편지를 넘겨줍니다.", "To save usage, {}'s conversation ({}k tokens) was set aside and continues in a new one with the board and recent letters.",
            self.room.name(now),
            used / 1000
        ));
        true
    }

    /// 새 대화에 넘겨줄 최근 글. 지금 전할 편지(`letter`)는 따로 가므로 뺀다.
    fn recent(&self, letter: bool) -> String {
        let start = self.room.context_start.min(self.room.messages.len());
        let mut list: Vec<_> = self.room.messages[start..]
            .iter()
            .filter(|message| message.id != self.user_id && message.from != "system" && !message.is_tool())
            .rev()
            .skip(usize::from(letter))
            .take(6)
            .map(|message| format!("[{}] {}", label_of(&message.from), shorten(&message.text, 3000)))
            .collect();
        list.reverse();
        list.join("\n\n")
    }

    pub(super) fn run_duo(&mut self) -> Result<()> {
        let Some(duo) = self.duo.take() else {
            return Ok(());
        };
        let setting = self.room.duo.clone();
        let line = setting.check.trim().to_owned();
        for id in ["claude", "codex"] {
            if !self
                .agents
                .iter()
                .any(|agent| agent.id == id && agent.executable.is_some())
            {
                return Err(trf!(
                    "공동 개발에는 Claude와 Codex가 모두 필요합니다. {} CLI를 연결해 주세요.", "Joint development needs both Claude and Codex. Connect the {} CLI.",
                    self.room.name(id)
                )
                .into());
            }
        }
        if let Some(codex) = self.agents.iter().find(|agent| agent.id == "codex") {
            super::drive_check(codex, &self.room.cwd)?;
        }
        let limits = Mutex::new(duo.claude_limits.clone());
        let base = usable_path(&self.room.cwd)?.join("orchestra-output");
        fs::create_dir_all(&base)?;
        let tag = shorten(&self.room.id, 8);
        let board = base.join(format!("board-{tag}.md"));
        if !board.exists() {
            fs::write(&board, board_text())?;
        }
        self.system(trf!(
            "공동 개발을 시작합니다. 최대 {}차례 · [작업판](<{}>)", "Joint development started. Up to {} turns · [board](<{}>)",
            setting.turns,
            board.display()
        ));

        let goal = self.compiled.prompt.clone();
        let material = std::mem::take(&mut self.compiled.material);
        let earlier = self.earlier();
        // 입력창에서 받는 사람을 고르면 그 AI가 먼저 받는다.
        let chosen = !self.room.recipient.is_empty();
        let mut now = if chosen { self.room.recipient() } else { agent_id(&setting.first) };
        let mut kind = String::from("plan");
        if !chosen {
            now = agent_id(task_rule(&self.tasks, &kind).assign(now));
        }
        // 이어 온 대화라도 이번 실행의 규칙과 목표는 한 번씩 알려 준다.
        let mut briefed: Vec<&'static str> = Vec::new();
        let mut letter = String::new();
        let mut author = now;
        let mut agreed: Option<&'static str> = None;
        let mut warned = false;
        let mut cut_before = false;

        for turn in 1..=setting.turns.max(1) {
            if self.stop.load(Ordering::Acquire) {
                return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
            }
            if let Some(reason) = shortage(&limits, setting.floor) {
                self.system(reason);
                return Ok(());
            }
            let single = one_shot(&kind);
            let mut rule = task_rule(&self.tasks, &kind);
            if !single
                && let Some(keep) = keep_previous(&self.room, now, rule.model(now), chrono::Utc::now())
            {
                self.system(trf!(
                    "모델을 바꾸면 대화({}천 토큰)를 새로 읽는 비용이 아끼는 값보다 커서, 이번 차례도 {}를 그대로 씁니다.", "Switching models would cost more to reread the conversation ({}k tokens) than it saves, so this turn keeps {}.",
                    self.room.context.get(now).map_or(0, |size| size[0]) / 1000,
                    [keep.model.as_deref(), keep.effort.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
                ));
                rule.claude = keep;
            }
            let mut prompt = String::new();
            let renewed = !single && self.renew(now, rule.model(now).model.as_deref());
            if renewed {
                briefed.retain(|agent| *agent != now);
            }
            if !single && !briefed.contains(&now) {
                prompt.push_str(&trf!(
                    "{}\n\n사용자의 요청\n{goal}\n\n", "{}\n\nThe user's request\n{goal}\n\n",
                    self.duo_rules(now, &board)
                ));
                let known = if now == "codex" {
                    &self.room.codex_main
                } else {
                    &self.room.session_id
                };
                let earlier = earlier.as_ref().filter(|_| known.is_none());
                if renewed {
                    prompt.push_str(&trf!(
                        "앞의 대화는 접어 두었습니다. 작업판을 먼저 읽고, 아래 최근 글에 이어서 일하세요.\n\n{}\n\n", "The earlier conversation was set aside. Read the board first, then carry on from the recent messages below.\n\n{}\n\n",
                        self.recent(!letter.is_empty())
                    ));
                }
                let earlier = earlier.filter(|_| !renewed);
                for text in earlier.into_iter().chain(&material) {
                    prompt.push_str(&trf!("참고 자료\n{}\n\n", "Reference material\n{}\n\n", shorten(text, 50_000)));
                }
                briefed.push(now);
            }
            // 한 번만 쓰는 대화에는 끼어든 말을 넣지 않고 다음 차례로 미룬다.
            let notes: Vec<String> = if single {
                Vec::new()
            } else {
                duo.cut.store(false, Ordering::Release);
                duo.notes
                    .lock()
                    .map(|mut notes| notes.drain(..).collect())
                    .unwrap_or_default()
            };
            if std::mem::take(&mut cut_before) && !single {
                prompt.push_str(tr(
                    "앞 차례는 사용자가 말을 바로 전하려고 중간에 끊었습니다. 하던 일을 이어서 하되, 아래 사용자의 말을 먼저 따르세요.\n\n",
                    "Your previous turn was cut short so the user's note could reach you now. Carry on with what you were doing, but follow the note below first.\n\n",
                ));
            }
            for note in notes {
                prompt.push_str(&trf!(
                    "사용자가 중간에 보낸 말입니다. 상대의 요청보다 먼저 따르고, 상대도 알 수 있게 편지에 옮겨 적으세요.\n{note}\n\n", "The user sent this in the middle of the work. Follow it before your partner's request, and copy it into your letter so your partner knows.\n{note}\n\n"
                ));
                agreed = None;
                let mut message = Message::new("user", note);
                message.to = Some(now.into());
                self.add(message);
            }
            let output = output_dir(&self.room)?;
            if single {
                prompt.push_str(&trf!(
                    "OCM 공동 개발에서 맡은 일입니다. 이 일만 하고 결과를 한국어로 알려 주세요. 결과 파일은 {output:?}에 저장하세요.{}\n\n전체 목표\n{goal}\n\n맡은 일\n{letter}", "This is a task from OCM joint development. Do only this task and report the result in the language of the goal. Save result files in {output:?}.{}\n\nOverall goal\n{goal}\n\nYour task\n{letter}",
                    if kind == "image" {
                        tr(" 내장 이미지 생성 도구를 사용하고, 실패하면 사유를 적으세요.", " Use the built-in image generation tool, and say why if it fails.")
                    } else {
                        tr(" 주어진 사실만 쓰고 지어내지 마세요.", " Use only the facts given and do not make anything up.")
                    }
                ));
            } else if letter.is_empty() {
                prompt.push_str(
                    tr("첫 차례입니다. 작업판을 채우고, 바로 할 수 있는 일부터 시작하세요.", "This is the first turn. Fill in the board and start with something you can do right away."),
                );
            } else {
                prompt.push_str(&trf!(
                    "{turn}번째 차례(최대 {}) · 이번 작업 종류: {}\n{}의 편지\n\n{letter}\n\n할 일을 마친 뒤 편지를 쓰고 끝에 {START} 블록을 붙이세요.", "Turn {turn} (max {}) · task kind: {}\nLetter from {}\n\n{letter}\n\nWhen you finish, write your letter and end it with the {START} block.",
                    setting.turns,
                    task_name(&kind),
                    label(author),
                ));
            }
            let answer = self.duo_turn(now, &kind, &rule, &prompt, single, &limits, &duo.cut);
            let (text, session) = match answer {
                Ok(Turn::Answer(text, session)) => (text, session),
                Ok(Turn::Cut) => {
                    let _ = fs::remove_dir(&output);
                    self.system(trf!(
                        "사용자의 말을 지금 전달하려고 {}의 차례를 끊었습니다. 같은 AI가 이어서 받습니다.", "Cut {}'s turn to deliver your note now. The same AI picks it up.",
                        label(now)
                    ));
                    cut_before = true;
                    continue;
                }
                stopped => {
                    let _ = fs::remove_dir(&output);
                    let Turn::Halted(reason) = stopped? else {
                        unreachable!()
                    };
                    self.system(trf!(
                        "{reason} 이어 가려면 같은 방에 다음 지시를 보내세요.", "{reason} To continue, send the next instruction in this chat."
                    ));
                    return Ok(());
                }
            };
            let (body, next) = if single {
                let next = Next {
                    to: author.into(),
                    kind: "review".into(),
                    status: "continue".into(),
                };
                (text.trim().to_owned(), next)
            } else {
                parse(&text, now)
            };
            let to = if single {
                author
            } else {
                agent_id(task_rule(&self.tasks, &next.kind).assign(&next.to))
            };
            let choice = rule.model(now);
            let mut message = Message::new(
                now,
                if body.is_empty() {
                    tr("결과 파일을 만들었습니다.", "Created the result files.")
                } else {
                    &body
                },
            );
            message.to = Some(to.into());
            message.work = Some(
                [
                    Some(task_name(&kind)),
                    choice.model.as_deref(),
                    choice.effort.as_deref(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            );
            // 따로 연 대화의 크기를 이어 쓰는 대화의 것으로 적지 않는다.
            let size = self.room.context.get(now).copied().filter(|_| single);
            let id = self.add(message);
            if single {
                match size {
                    Some(size) => self.room.context.insert(now.into(), size),
                    None => self.room.context.remove(now),
                };
            }
            publish(
                &mut self.room,
                &output,
                &id,
                session.as_deref().filter(|_| now == "codex" && single),
            )?;
            if let Some(session) = session.as_deref().filter(|_| now == "codex" && single)
                && let Some(codex) = self.agents.iter().find(|agent| agent.id == "codex").cloned()
            {
                self.put_away(&codex, session);
            }
            let _ = fs::remove_dir(&output);
            letter = body;
            let made: Vec<String> = self
                .room
                .files
                .iter()
                .filter(|file| file.message_id == id)
                .map(|file| format!("- {}", file.path.display()))
                .collect();
            if !made.is_empty() {
                letter.push_str(&trf!("\n\n만든 파일\n{}", "\n\nFiles created\n{}", made.join("\n")));
            }
            if setting.snapshot {
                let note = trf!("OCM 공동 개발 {turn}번째 차례 · {}", "OCM joint development turn {turn} · {}", self.room.name(now));
                let name = format!("{tag}/{}-{turn:02}", shorten(&self.id, 8));
                if let Err(error) = snapshot(&self.room.cwd, &name, &note)
                    && !warned
                {
                    warned = true;
                    self.system(trf!(
                        "되돌리기 지점을 남기지 못했습니다. 작업은 계속합니다.\n{error}", "Could not save a restore point. Work continues.\n{error}"
                    ));
                }
            }
            let _ = self.tx.send(Event::Stored(Box::new(self.room.clone())));

            if next.status == "ask" {
                // 사용자의 답은 물어본 AI가 받는다.
                self.room.recipient = now.into();
                let mut message = Message::new("system", trf!(
                    "{}가 사용자의 결정을 기다립니다. 답을 보내면 이어서 진행합니다.", "{} is waiting for your decision. Send an answer to continue.",
                    self.room.name(now)
                ));
                message.kind = Some("ask".into());
                self.add(message);
                let _ = self.tx.send(Event::Stored(Box::new(self.room.clone())));
                return Ok(());
            }
            if next.status != "done" {
                agreed = None;
                if !single {
                    author = now;
                }
                now = to;
                kind = next.kind;
                continue;
            }
            let mut passed = true;
            if !line.is_empty() {
                self.step(now, tr("완료 확인 명령 실행 중", "Running the completion check"));
                let (ok, log) = check(&self.room.cwd, &line, &self.stop)?;
                passed = ok;
                self.system(trf!(
                    "확인 명령 `{line}` {}", "Check command `{line}` {}",
                    if ok { tr("성공", "succeeded") } else { tr("실패", "failed") }
                ));
                if !ok {
                    letter.push_str(&trf!(
                        "\n\nOCM이 완료 확인 명령을 실행했지만 실패했습니다.\n```\n{log}\n```", "\n\nOCM ran the completion check and it failed.\n```\n{log}\n```"
                    ));
                }
            }
            let waiting = duo.notes.lock().is_ok_and(|notes| !notes.is_empty());
            if passed && agreed == Some(peer(now)) && !waiting {
                self.system(trf!(
                    "두 AI가 모두 완료를 확인했습니다. {turn}차례 만에 끝났습니다.", "Both AIs confirmed the work is done. Finished in {turn} turns."
                ));
                return Ok(());
            }
            author = now;
            if passed {
                agreed = Some(now);
                letter.push_str(tr("\n\n상대는 완료라고 판단했습니다. 완료 조건을 직접 확인하고, 동의하면 status를 done으로 답하세요. 부족하면 고치거나 이유를 적어 돌려보내세요.", "\n\nYour partner thinks the work is done. Check the completion criteria yourself and answer with status done if you agree. Otherwise fix it or send it back with the reason."));
                now = peer(now);
                kind = "review".into();
            } else {
                agreed = None;
                now = to;
                kind = "code".into();
            }
        }
        self.system(trf!(
            "정해 둔 {}차례를 모두 썼습니다. 이어 가려면 다음 지시를 보내세요.", "All {} turns have been used. To continue, send the next instruction.",
            setting.turns
        ));
        Ok(())
    }

    fn duo_turn(
        &mut self,
        now: &str,
        kind: &str,
        rule: &TaskRule,
        prompt: &str,
        single: bool,
        limits: &Mutex<Limits>,
        cut: &AtomicBool,
    ) -> Result<Turn> {
        self.step(now, &trf!("{} 중", "Working on: {}", task_name(kind)));
        let agent = self
            .agents
            .iter()
            .find(|agent| agent.id == now)
            .cloned()
            .ok_or(tr("연결된 AI를 찾을 수 없습니다.", "The connected AI was not found."))?;
        let choice = rule.model(now).clone();
        let mut models = ModelChoice {
            permission: self.room.models.permission.clone(),
            ..Default::default()
        };
        if now == "codex" {
            models.codex_model = choice.model;
            models.codex_effort = choice.effort;
        } else {
            models.claude_model = choice.model;
            models.claude_effort = choice.effort;
        }
        let line = self.room.duo.check.trim();
        let allow = if line.is_empty() || line.contains(['(', ')', ',']) {
            Vec::new()
        } else {
            vec![format!("Bash({line})"), format!("PowerShell({line})")]
        };
        let resume = match (single, now) {
            (true, _) => None,
            (_, "codex") => self.room.codex_main.clone(),
            _ => self.room.session_id.clone(),
        };
        let fresh = store::id();
        let started = Cell::new(None);
        let halt = AtomicBool::new(false);
        let cutting = AtomicBool::new(false);
        let finished = AtomicBool::new(false);
        let reason = Mutex::new(None);
        let minutes = self.room.duo.minutes.max(1);
        let floor = self.room.duo.floor;
        let stop = self.stop.clone();
        let response = thread::scope(|scope| {
            scope.spawn(|| {
                let begun = Instant::now();
                let mut looked = Instant::now();
                while !finished.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(150));
                    if stop.load(Ordering::Acquire) {
                        halt.store(true, Ordering::Release);
                        return;
                    }
                    // 한 번만 쓰는 대화(그림·문구)는 끊지 않는다. 그 말은 다음 차례에 간다.
                    if !single && cut.load(Ordering::Acquire) {
                        cutting.store(true, Ordering::Release);
                        halt.store(true, Ordering::Release);
                        return;
                    }
                    let found;
                    if begun.elapsed() > Duration::from_secs(u64::from(minutes) * 60) {
                        found = Some(trf!("한 차례의 최대 시간 {minutes}분을 넘겨 멈췄습니다.", "Stopped after passing the {minutes}-minute limit for one turn."));
                    } else if looked.elapsed() > Duration::from_secs(60) {
                        looked = Instant::now();
                        found = shortage(limits, floor);
                    } else {
                        // 시작하자마자 알려 준 한도가 모자라면 일을 벌이기 전에 멈춘다.
                        found = claude_shortage(limits, floor);
                    }
                    if found.is_some() {
                        if let Ok(mut slot) = reason.lock() {
                            *slot = found;
                        }
                        halt.store(true, Ordering::Release);
                        return;
                    }
                }
            });
            let response = invoke(
                &agent,
                prompt,
                Invocation {
                    cwd: &self.room.cwd,
                    title: &self.room.title,
                    stop: &halt,
                    instruction: None,
                    resume: resume.as_deref(),
                    session_id: Some(&fresh),
                    uuid: None,
                    material: &[],
                    images: &[],
                    started: Some(&started),
                    models: &models,
                    allow: &allow,
                    limits: Some(limits),
                    once: single,
                    compact: Some(COMPACT),
                },
                &self.tx,
            );
            finished.store(true, Ordering::Release);
            response
        });
        // 도중에 멈춰도 이어 갈 수 있게 대화 ID를 먼저 남긴다.
        let session = response
            .as_ref()
            .ok()
            .and_then(|answer| answer.session.clone())
            .or_else(|| started.take())
            .filter(|id| store::is_id(id));
        if let Some(id) = &session {
            if now == "codex" {
                if !self.room.codex_sessions.contains(id) {
                    self.room.codex_sessions.push(id.clone());
                    let task = if single { task_name(kind) } else { tr("공동 개발", "Joint development") };
                    let _ = codex_rename(&agent, id, &codex_title(&self.room.title, task));
                }
                if !single {
                    self.room.codex_main = Some(id.clone());
                }
            } else if !single {
                self.room.session_id = Some(id.clone());
            }
        }
        if cutting.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
            return Ok(Turn::Cut);
        }
        match response {
            Ok(answer) => Ok(Turn::Answer(answer.text, session)),
            Err(error) => match reason.into_inner().ok().flatten() {
                Some(reason) => Ok(Turn::Halted(reason)),
                None => Err(error),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    /// Claude가 화면 조작을 다음 일로 적으면 Codex에게 간다. Claude는 OCM에서 Computer Use를 못 쓴다.
    #[test]
    fn desktop_control_goes_to_codex() {
        let (_, next) = parse(&format!("런처에서 받아 주세요\n{START}\n{{\"next\":\"claude\",\"kind\":\"desktop\",\"status\":\"continue\"}}\n{END}"), "claude");
        assert_eq!(next.kind, "desktop");
        assert_eq!(task_rule(&store::TaskRules::new(), &next.kind).assign(&next.to), "codex");
    }

    /// 캐시가 살아 있는 큰 대화에서는 조금 싼 모델로 내리지 않고, 훨씬 싼 모델이나 작은 대화는 바꾼다.
    #[test]
    fn a_model_switch_is_skipped_when_rereading_costs_more_than_it_saves() {
        let now = chrono::Utc::now();
        let mut room = store::Room::default();
        let mut message = Message::new("claude", "끝");
        message.time = (now - chrono::Duration::minutes(10)).to_rfc3339();
        message.work = Some(format!("{} · claude-opus-5-5 · high", task_name("plan")));
        message.steps = vec![String::new(); 7];
        room.messages.push(message);
        room.context.insert("claude".into(), [100_000, 1_000_000]);
        let pick = |model: &str, effort: &str| store::TaskModel { model: Some(model.into()), effort: Some(effort.into()) };
        let opus = pick("claude-opus-5-5", "high");
        // Sonnet: 다시 읽는 데 $0.40, 8번 호출로 아끼는 값은 $0.16 → 그대로 Opus.
        assert!(keep_previous(&room, "claude", &pick("claude-sonnet-5-5", "high"), now) == Some(opus.clone()));
        // 같은 모델에서 추론 수준만 낮춰도 캐시가 깨진다 → 그대로.
        assert!(keep_previous(&room, "claude", &pick("claude-opus-5-5", "low"), now) == Some(opus.clone()));
        // Haiku: 다시 읽는 값이 아주 싸서 바꾸는 편이 이득.
        assert!(keep_previous(&room, "claude", &pick("claude-haiku-5-5", "high"), now).is_none());
        // 더 좋은 모델로 올리는 것은 막지 않는다.
        assert!(keep_previous(&room, "claude", &pick("claude-fable-5-2", "high"), now).is_none());
        // Codex는 가격을 몰라 판단하지 않는다.
        assert!(keep_previous(&room, "codex", &pick("gpt-x", "low"), now).is_none());
        // 대화가 작으면 다시 읽어도 싸다.
        room.context.insert("claude".into(), [10_000, 1_000_000]);
        assert!(keep_previous(&room, "claude", &pick("claude-sonnet-5-5", "high"), now).is_none());
        // 캐시가 이미 식었으면 지킬 것이 없다.
        room.context.insert("claude".into(), [100_000, 1_000_000]);
        room.messages[0].time = (now - chrono::Duration::hours(2)).to_rfc3339();
        assert!(keep_previous(&room, "claude", &pick("claude-sonnet-5-5", "high"), now).is_none());
    }

    use super::*;
    use crate::usage::Window;

    #[test]
    fn letter_and_next_turn_are_separated() {
        let text = format!(
            "했습니다.\n{START}\n{{\"next\":\"codex\",\"kind\":\"image\",\"status\":\"continue\"}}\n{END}"
        );
        let (body, next) = parse(&text, "claude");
        assert_eq!(body, "했습니다.");
        assert_eq!((next.to.as_str(), next.kind.as_str()), ("codex", "image"));
        let (body, next) = parse("형식 없이 답함", "codex");
        assert_eq!(body, "형식 없이 답함");
        assert_eq!(
            (next.to.as_str(), next.status.as_str()),
            ("claude", "continue")
        );
        let odd = format!("x{START}{{\"next\":\"rm\",\"kind\":\"?\",\"status\":\"done\"}}");
        let (_, next) = parse(&odd, "codex");
        assert_eq!(
            (next.to.as_str(), next.kind.as_str(), next.status.as_str()),
            ("claude", "code", "done")
        );
    }

    #[test]
    fn conversation_counts_as_cached_only_with_the_same_model_and_soon_after() {
        let mut room = store::Room::new("방".into(), std::env::temp_dir());
        let now = chrono::Utc::now();
        assert!(!cached(&room, "codex", Some("gpt-x"), now));
        let mut message = Message::new("codex", "편지");
        message.work = Some(format!("{} · gpt-x · high", task_name("code")));
        room.messages.push(message);
        let mut message = Message::new("codex", "그림");
        message.work = Some(format!("{} · gpt-y · low", task_name("image")));
        room.messages.push(message);
        assert!(cached(&room, "codex", Some("gpt-x"), now));
        assert!(!cached(&room, "codex", Some("gpt-y"), now));
        assert!(!cached(&room, "codex", None, now));
        assert!(!cached(&room, "codex", Some("gpt-x"), now + chrono::Duration::hours(2)));
        // 일반 대화에서 쓴 모델과도 견준다.
        room.models.claude_model = Some("claude-x".into());
        room.messages.push(Message::new("claude", "답"));
        assert!(cached(&room, "claude", Some("claude-x"), now));
        assert!(!cached(&room, "claude", Some("claude-z"), now));
    }

    #[test]
    fn fixed_owner_overrides_the_requested_agent() {
        let rules = store::TaskRules::new();
        let image = task_rule(&rules, "image");
        assert_eq!(image.assign("claude"), "codex");
        assert_eq!(image.codex.model.as_deref(), Some("gpt-5.6-luna"));
        assert_eq!(task_rule(&rules, "code").assign("claude"), "claude");
    }

    #[test]
    fn usage_floor_stops_only_below_the_limit() {
        let window = |used| {
            Some(Window {
                used: Some(used),
                resets_at: Some(1000),
                limited: false,
            })
        };
        let limits = Limits {
            short: window(50.0),
            week: window(85.0),
            ..Default::default()
        };
        assert_eq!(low(&limits, 20, 10), Some(("주간 한도", 15.0)));
        assert_eq!(low(&limits, 10, 10), None);
        assert_eq!(low(&limits, 0, 10), None);
        assert_eq!(low(&limits, 20, 2000), None);
    }

    #[test]
    fn snapshot_leaves_branch_and_staging_alone() {
        let folder = std::env::temp_dir().join(format!("ocm-snap-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        git(&folder, None, &["init", "-q"]).unwrap();
        fs::write(folder.join("a.txt"), "1").unwrap();
        snapshot(&folder, "t/1", "첫 지점").unwrap();
        assert_eq!(
            git(&folder, None, &["status", "--short"]).unwrap(),
            "?? a.txt"
        );
        assert_eq!(
            git(&folder, None, &["show", "refs/ocm/t/1:a.txt"]).unwrap(),
            "1"
        );
        assert!(git(&folder, None, &["rev-parse", "--verify", "-q", "HEAD"]).is_err());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn check_command_reports_success_and_failure() {
        let stop = AtomicBool::new(false);
        let cwd = std::env::temp_dir();
        assert!(check(&cwd, "echo ok", &stop).unwrap().0);
        let (ok, log) = check(&cwd, if cfg!(windows) { "echo \"bad\" & exit /b 3" } else { "echo '\"bad\"'; exit 3" }, &stop).unwrap();
        assert!(!ok && log.contains("bad"));
    }
}
