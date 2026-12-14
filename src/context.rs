use crate::{tr, trf};
use crate::{
    Result, shorten,
    store::{self, Message, Reference, Room},
    usable_path,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn claude_home() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude"))
}

#[derive(Clone)]
pub struct NativeSession {
    pub id: String,
    pub title: String,
    pub cwd: Option<PathBuf>,
    pub modified: Option<SystemTime>,
    path: PathBuf,
}

impl NativeSession {
    /// 세션 목록에 붙이는 설명: 프로젝트 폴더 이름과 마지막 수정일.
    pub fn label(&self) -> String {
        let mut parts = vec!["Claude".to_owned()];
        if let Some(name) = self.cwd.as_deref().and_then(Path::file_name) {
            parts.push(shorten(&name.to_string_lossy(), 22));
        }
        if let Some(modified) = self.modified {
            let time: chrono::DateTime<chrono::Local> = modified.into();
            parts.push(time.format("%y.%m.%d").to_string());
        }
        parts.join(" · ")
    }
}

fn project_transcripts() -> Vec<(SystemTime, PathBuf)> {
    let Ok(projects) = fs::read_dir(claude_home().join("projects")) else {
        return Vec::new();
    };
    projects
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| fs::read_dir(entry.path()).ok())
        .flatten()
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            let file_id = path.file_stem()?.to_str()?;
            if path.extension()?.to_str()? != "jsonl" || !store::is_id(file_id) {
                return None;
            }
            Some((file.metadata().ok()?.modified().ok()?, path))
        })
        .collect()
}

fn load_meta(path: &Path) -> Option<NativeSession> {
    let mut file = File::open(path).ok()?;
    let mut head = Vec::new();
    (&mut file).take(64 * 1024).read_to_end(&mut head).ok()?;
    let mut tail = Vec::new();
    let len = file.metadata().ok()?.len();
    if len > 64 * 1024 {
        file.seek(SeekFrom::Start(len - 64 * 1024)).ok()?;
        file.read_to_end(&mut tail).ok()?;
    }
    let mut cwd = None;
    let mut sample = None;
    let mut title = None;
    for line in head
        .split(|byte| *byte == b'\n')
        .chain(tail.split(|byte| *byte == b'\n'))
    {
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if cwd.is_none() {
            cwd = record["cwd"].as_str().map(PathBuf::from);
        }
        if record["type"] == "custom-title" {
            title = record["customTitle"]
                .as_str()
                .or(record["title"].as_str())
                .map(str::to_owned)
                .or(title);
        }
        if sample.is_none() && record["type"] == "user" {
            let text = transcript_text(&record);
            if !text.is_empty() && !text.starts_with('<') {
                sample = Some(shorten(&text, 80));
            }
        }
    }
    let id = path.file_stem()?.to_str()?.to_owned();
    Some(NativeSession {
        id,
        title: title
            .or(sample)
            .unwrap_or_else(|| tr("제목 없는 Claude 세션", "Untitled Claude session").into()),
        cwd,
        modified: file.metadata().ok().and_then(|meta| meta.modified().ok()),
        path: path.into(),
    })
}

pub fn native_sessions() -> Vec<NativeSession> {
    let mut files = project_transcripts();
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    files
        .iter()
        .filter_map(|entry| load_meta(&entry.1))
        .collect()
}

pub fn find_native(key: &str) -> Result<NativeSession> {
    if store::is_id(key) {
        return project_transcripts()
            .into_iter()
            .find(|(_, path)| path.file_stem().is_some_and(|id| id == key))
            .and_then(|(_, path)| load_meta(&path))
            .ok_or_else(|| tr("로컬 Claude 세션을 찾을 수 없습니다.", "Local Claude session not found.").into());
    }
    let mut matches = native_sessions()
        .into_iter()
        .filter(|item| item.title.eq_ignore_ascii_case(key));
    let first = matches
        .next()
        .ok_or(tr("로컬 Claude 세션을 찾을 수 없습니다.", "Local Claude session not found."))?;
    if matches.next().is_some() {
        return Err(tr("이름이 같은 세션이 있습니다. 목록에서 세션을 선택해 주세요.", "Several sessions share that name. Choose one from the list.").into());
    }
    Ok(first)
}

fn transcript_text(record: &Value) -> String {
    let content = &record["message"]["content"];
    if let Some(text) = content.as_str() {
        return text.trim().to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_owned()
}

const TOOL_INPUT: usize = 1_500;
const TOOL_RESULT: usize = 2_500;

fn first_line(text: &str, limit: usize) -> String {
    shorten(text.trim().lines().next().unwrap_or_default(), limit)
}

/// 도구 호출 한 건의 제목과 상세 내용.
pub(crate) fn tool_call(name: &str, input: &Value) -> (String, String) {
    let field = |key: &str| input[key].as_str().unwrap_or_default();
    let (summary, detail) = match name {
        "Bash" | "PowerShell" => (
            first_line(field("command"), 110),
            field("command").to_owned(),
        ),
        "Read" => (field("file_path").to_owned(), String::new()),
        "Edit" => (
            field("file_path").to_owned(),
            trf!(
                "변경 전\n{}\n\n변경 후\n{}", "Before\n{}\n\nAfter\n{}",
                shorten(field("old_string"), TOOL_INPUT / 2),
                shorten(field("new_string"), TOOL_INPUT / 2)
            ),
        ),
        "Write" => (field("file_path").to_owned(), field("content").to_owned()),
        "NotebookEdit" => (
            field("notebook_path").to_owned(),
            field("new_source").to_owned(),
        ),
        "Grep" | "Glob" => (field("pattern").to_owned(), field("path").to_owned()),
        "Agent" | "Task" => (field("description").to_owned(), field("prompt").to_owned()),
        "WebFetch" => (field("url").to_owned(), field("prompt").to_owned()),
        "WebSearch" => (field("query").to_owned(), String::new()),
        "Skill" => (field("skill").to_owned(), field("args").to_owned()),
        _ => {
            let summary = input
                .as_object()
                .into_iter()
                .flat_map(|fields| fields.values())
                .find_map(Value::as_str)
                .map(|text| first_line(text, 110))
                .unwrap_or_default();
            let detail = if input.as_object().is_some_and(|fields| !fields.is_empty()) {
                serde_json::to_string_pretty(input).unwrap_or_default()
            } else {
                String::new()
            };
            (summary, detail)
        }
    };
    let title = if summary.is_empty() {
        name.to_owned()
    } else {
        format!(
            "{name} · {}",
            shorten(&summary.replace(['\r', '\n'], " "), 140)
        )
    };
    (title, shorten(detail.trim(), TOOL_INPUT))
}

fn tool_result(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.trim().to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match block["type"].as_str() {
            Some("text") => block["text"].as_str().map(str::to_owned),
            Some("image") => Some(tr("[이미지]", "[image]").into()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Claude Code가 사용자 메시지에 끼워 넣는 태그를 사람이 읽는 글로 바꾼다.
/// 화면에 보일 내용이 없으면 None.
fn user_text(text: &str) -> Option<String> {
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)<command-name>\s*(.*?)\s*</command-name>").expect("명령 태그")
    });
    static ARGS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)<command-args>\s*(.*?)\s*</command-args>").expect("명령 인자 태그")
    });
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
        let tags = "system-reminder|local-command-stdout|local-command-stderr|local-command-caveat|command-message|command-contents|task-notification";
        Regex::new(&format!(r"(?s)<({tags})>.*?</({tags})>")).expect("숨김 태그")
    });
    if let Some(command) = COMMAND.captures(text) {
        let name = command[1].trim();
        let name = if name.starts_with('/') {
            name.to_owned()
        } else {
            format!("/{name}")
        };
        let args = ARGS
            .captures(text)
            .map(|found| found[1].trim().to_owned())
            .unwrap_or_default();
        return Some(format!("{name} {args}").trim().to_owned());
    }
    let visible = HIDDEN.replace_all(text, "");
    let visible = visible.trim();
    (!visible.is_empty()).then(|| visible.to_owned())
}

/// Claude Code 세션 기록을 대화, 도구 호출, 요약까지 순서대로 읽는다.
/// 하위 에이전트 내부 대화는 넣지 않고, 그 호출과 결과만 도구 기록으로 남긴다.
pub fn read_native(session: &NativeSession) -> Result<Vec<Message>> {
    read_transcript(&session.path)
}

fn read_transcript(path: &Path) -> Result<Vec<Message>> {
    let mut output: Vec<Message> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    for line in BufReader::new(File::open(path)?).lines() {
        let Ok(record) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        if record["isSidechain"] == true
            || !record["parent_tool_use_id"].is_null()
            || record["isMeta"] == true
        {
            continue;
        }
        let from = match record["type"].as_str() {
            Some("user") => "user",
            Some("assistant") => "claude",
            _ => continue,
        };
        let stamp = |mut message: Message| {
            if let Some(timestamp) = record["timestamp"].as_str() {
                message.time = timestamp.to_owned();
            }
            message
        };
        let speech = |text: &str| {
            let text = if from == "user" {
                user_text(text)?
            } else {
                text.trim().to_owned()
            };
            if text.is_empty() {
                return None;
            }
            let mut message = stamp(Message::new(from, shorten(&text, 100_000)));
            message.native_message_id = record["uuid"].as_str().map(str::to_owned);
            Some(message)
        };
        let content = &record["message"]["content"];
        if record["isCompactSummary"] == true {
            let mut message = stamp(Message::new(
                "claude",
                trf!(
                    "이전 대화 요약 · 문맥 압축\n{}", "Summary of earlier conversation · compacted context\n{}",
                    shorten(&transcript_text(&record), 20_000)
                ),
            ));
            message.kind = Some("tool".into());
            output.push(message);
            continue;
        }
        if let Some(text) = content.as_str() {
            output.extend(speech(text));
            continue;
        }
        let mut pending: Vec<&str> = Vec::new();
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => pending.extend(block["text"].as_str()),
                Some("image") => pending.push(tr("[이미지 첨부]", "[image attached]")),
                Some("tool_use") => {
                    output.extend(speech(&std::mem::take(&mut pending).join("\n\n")));
                    let (title, detail) =
                        tool_call(block["name"].as_str().unwrap_or(tr("도구", "Tool")), &block["input"]);
                    let mut message = stamp(Message::new("claude", format!("{title}\n{detail}")));
                    message.kind = Some("tool".into());
                    if let Some(id) = block["id"].as_str() {
                        calls.insert(id.to_owned(), output.len());
                    }
                    output.push(message);
                }
                Some("tool_result") => {
                    let Some(message) = block["tool_use_id"]
                        .as_str()
                        .and_then(|id| calls.remove(id))
                        .and_then(|index| output.get_mut(index))
                    else {
                        continue;
                    };
                    let result = tool_result(&block["content"]);
                    let failed = block["is_error"] == true;
                    if failed {
                        if let Some((title, detail)) = message.text.split_once('\n') {
                            message.text = trf!("{title} · 오류\n{detail}", "{title} · Error\n{detail}");
                        }
                    }
                    if !result.is_empty() {
                        message.text = format!(
                            "{}\n\n{}\n{}",
                            message.text.trim_end(),
                            if failed { tr("오류", "Error") } else { tr("결과", "Result") },
                            shorten(&result, TOOL_RESULT)
                        );
                    }
                }
                _ => {}
            }
        }
        output.extend(speech(&pending.join("\n\n")));
    }
    Ok(output)
}

pub fn rename_native(session_id: &str, title: &str) -> Result<()> {
    let session = find_native(session_id)?;
    let row = json!({"type":"custom-title", "customTitle":title, "sessionId":session_id});
    let mut file = OpenOptions::new().append(true).open(session.path)?;
    file.write_all(format!("{}\n", row).as_bytes())?;
    Ok(())
}

// Claude reads a fork as its own local transcript. Rewrite transcript IDs and
// parent links together, keeping model tool-use identifiers intact.
pub fn fork_native(source: &Room, branch: &mut Room) -> Result<()> {
    let session = find_native(
        source
            .session_id
            .as_deref()
            .ok_or(tr("기존 세션이 없습니다.", "There is no existing session."))?,
    )?;
    let point = branch
        .messages
        .iter()
        .rev()
        .find_map(|message| message.native_message_id.as_deref())
        .ok_or(tr("이 분기점에 해당하는 Claude 메시지가 없습니다.", "There is no Claude message at this fork point."))?;
    if branch.context_start >= branch.messages.len() {
        return Err(tr("초기화 이후 Claude 문맥이 없습니다.", "There is no Claude context after the reset.").into());
    }
    let mut transcript = Vec::new();
    let mut reached = false;
    for line in BufReader::new(File::open(&session.path)?).lines() {
        let Ok(entry) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let is_point = entry["uuid"] == point;
        if matches!(
            entry["type"].as_str(),
            Some("user" | "assistant" | "system" | "attachment")
        ) {
            transcript.push(entry);
        }
        if is_point {
            reached = true;
            break;
        }
    }
    if !reached {
        return Err(tr("Claude 기록에서 포크할 지점을 찾을 수 없습니다.", "The fork point was not found in the Claude history.").into());
    }
    let new_id = store::id();
    let ids: BTreeMap<String, String> = transcript
        .iter()
        .filter_map(|record| record["uuid"].as_str())
        .map(|id| (id.to_owned(), store::id()))
        .collect();
    let path = session.path.with_file_name(format!("{new_id}.jsonl"));
    let temp = path.with_extension("tmp");
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        for mut row in transcript {
            for key in ["uuid", "parentUuid", "logicalParentUuid"] {
                if let Some(old) = row[key].as_str() {
                    row[key] = ids.get(old).map_or(Value::Null, |value| json!(value));
                }
            }
            if row.get("sessionId").is_some() {
                row["sessionId"] = json!(new_id);
            }
            serde_json::to_writer(&mut file, &row)?;
            file.write_all(b"\n")?;
        }
        writeln!(
            file,
            "{}",
            json!({"type":"custom-title", "customTitle":branch.title, "sessionId":new_id})
        )?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    for message in &mut branch.messages {
        message.native_message_id = message
            .native_message_id
            .as_ref()
            .and_then(|id| ids.get(id).cloned());
    }
    branch.session_id = Some(new_id);
    branch.fork_replays_history = false;
    Ok(())
}

pub struct Compiled {
    pub prompt: String,
    pub refs: Vec<Reference>,
    pub material: Vec<String>,
}

static MENTIONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?m)(^|[\s(])(?:\.@(세션|파일|session|file)\(\s*("[^"\n]*"|[^)\n]+)\s*\)|\.@(세션|파일|session|file)(?:\s*:\s*|\s+)("[^"\n]*"|[^\s,)]+)|@("[^"\n]*"|[^@\s<>"`',;!?()]+))"#
).expect("참조 문법")
});

pub fn compile(text: &str, room: &Room, rooms: &[Room]) -> Result<Compiled> {
    let mut output = Compiled {
        prompt: String::new(),
        refs: Vec::new(),
        material: Vec::new(),
    };
    let mut previous = 0;
    for captures in MENTIONS.captures_iter(text) {
        let whole = captures.get(0).unwrap();
        let prefix = captures.get(1).unwrap();
        let key = captures
            .get(3)
            .or_else(|| captures.get(5))
            .or_else(|| captures.get(6))
            .unwrap()
            .as_str()
            .trim()
            .trim_matches('"');
        let kind = captures
            .get(2)
            .or_else(|| captures.get(4))
            .map(|item| item.as_str());
        let found = if matches!(kind, Some("세션" | "session")) {
            None
        } else {
            resolve_file(&room.cwd, key)
        };
        if kind.is_none() && found.is_none() {
            continue;
        }
        if output.refs.len() >= 12 {
            return Err(tr("한 메시지에서 파일이나 세션을 최대 12개까지 참조할 수 있습니다.", "One message can reference up to 12 files or sessions.").into());
        }
        output.prompt.push_str(&text[previous..prefix.end()]);
        let token = Some(text[prefix.end()..whole.end()].to_owned());
        if matches!(kind, Some("세션" | "session")) {
            let mut matches = rooms
                .iter()
                .filter(|item| item.deleted_at.is_none() && item.id != room.id)
                .filter(|item| {
                    item.id.eq_ignore_ascii_case(key)
                        || item.session_id.as_deref() == Some(key)
                        || item.title.eq_ignore_ascii_case(key)
                });
            let (title, room_id, transcript) = if let Some(old) = matches.next() {
                if matches.next().is_some() {
                    return Err(
                        tr("이름이 같은 채팅방이 있습니다. 목록에서 하나를 선택해 주세요.", "Several chats share that name. Choose one from the list.").into(),
                    );
                }
                (old.title.clone(), Some(old.id.clone()), recent(old))
            } else {
                let session = find_native(key)?;
                let imported = Room {
                    messages: read_native(&session)?,
                    ..Default::default()
                };
                (session.title, None, recent(&imported))
            };
            output.prompt.push_str(&trf!("[참조 세션 · {title}]", "[referenced session · {title}]"));
            output
                .material
                .push(trf!("참고 자료 · {title}\n{transcript}", "Reference · {title}\n{transcript}"));
            output.refs.push(Reference {
                kind: "session".into(),
                title,
                token,
                room_id,
                path: None,
            });
        } else {
            let path = found.ok_or_else(|| trf!("파일 또는 폴더를 찾을 수 없습니다 · {key}", "File or folder not found · {key}"))?;
            output.prompt.push_str(&format!("@\"{}\"", path.display()));
            output
                .material
                .push(trf!("사용자가 선택한 파일·폴더 · {}", "File or folder chosen by the user · {}", path.display()));
            output.refs.push(Reference {
                kind: "file".into(),
                title: key.into(),
                token,
                path: Some(path),
                room_id: None,
            });
        }
        previous = whole.end();
    }
    output.prompt.push_str(&text[previous..]);
    Ok(output)
}

fn recent(room: &Room) -> String {
    let spoken: Vec<Message> = room
        .messages
        .iter()
        .filter(|message| !message.is_tool())
        .cloned()
        .collect();
    shorten(
        &room.transcript(&spoken[spoken.len().saturating_sub(24)..]),
        12_000,
    )
}

fn resolve_file(cwd: &Path, input: &str) -> Option<PathBuf> {
    let absolute = if let Some(relative) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))
    {
        home().join(relative)
    } else {
        cwd.join(input)
    };
    usable_path(&absolute)
        .ok()
        .filter(|path| path.is_file() || path.is_dir())
}

pub fn files(cwd: &Path, query: &str) -> Vec<String> {
    let needle = query.to_lowercase().replace('\\', "/");
    let mut queue = VecDeque::from([(cwd.to_path_buf(), 0)]);
    let mut candidates = Vec::new();
    let mut count = 0;
    while let Some((path, depth)) = queue.pop_front() {
        let Ok(files) = fs::read_dir(path) else {
            continue;
        };
        for item in files.flatten() {
            count += 1;
            if count > 2500 || candidates.len() >= 30 {
                return candidates;
            }
            let label = item.file_name().to_string_lossy().into_owned();
            if label.starts_with('.')
                || ["target", "node_modules", "orchestra-output"].contains(&label.as_str())
            {
                continue;
            }
            let Ok(kind) = item.file_type() else { continue };
            let path = item.path();
            let display = path
                .strip_prefix(cwd)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if (kind.is_dir() || kind.is_file()) && display.to_lowercase().contains(&needle) {
                candidates.push(display);
            }
            if kind.is_dir() && depth < 4 {
                queue.push_back((path, depth + 1));
            }
        }
    }
    candidates
}

pub fn commands(room: &Room) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    for command in &room.claude_commands {
        result.insert(command.clone(), "Claude CLI".into());
    }
    for (base, scope) in [
        (claude_home(), tr("개인", "Personal")),
        (room.cwd.join(".claude"), tr("프로젝트", "Project")),
    ] {
        if let Ok(entries) = fs::read_dir(base.join("skills")) {
            for entry in entries.flatten() {
                let skill = entry.path().join("SKILL.md");
                if skill.is_file()
                    && !fs::read_to_string(skill)
                        .unwrap_or_default()
                        .lines()
                        .take(24)
                        .any(|line| line.trim() == "user-invocable: false")
                {
                    result.insert(
                        entry.file_name().to_string_lossy().into_owned(),
                        trf!("{scope} 스킬", "{scope} skill"),
                    );
                }
            }
        }
        command_files(&base.join("commands"), "", scope, &mut result, 0);
    }
    result
}

fn command_files(
    folder: &Path,
    prefix: &str,
    scope: &str,
    result: &mut BTreeMap<String, String>,
    depth: usize,
) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten().take(150) {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth < 3 {
            command_files(
                &path,
                &format!("{prefix}{}:", entry.file_name().to_string_lossy()),
                scope,
                result,
                depth + 1,
            );
        } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "md") {
            result.insert(
                format!(
                    "{prefix}{}",
                    path.file_stem().unwrap_or_default().to_string_lossy()
                ),
                trf!("{scope} 명령", "{scope} command"),
            );
        }
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;

    #[test]
    fn transcript_keeps_speech_tools_and_results_in_order() {
        let path = std::env::temp_dir().join(format!("ocm-native-{}.jsonl", store::id()));
        let rows = [
            json!({"type":"user","uuid":"u1","timestamp":"2026-11-01T00:00:00Z","message":{"content":"빌드해 줘"}}),
            json!({"type":"user","isMeta":true,"message":{"content":"숨김"}}),
            json!({"type":"assistant","uuid":"a1","message":{"content":[
                {"type":"text","text":"빌드합니다."},
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo build\n--release"}},
                {"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"C:/a.rs"}}]}}),
            json!({"type":"user","uuid":"u2","message":{"content":[
                {"type":"tool_result","tool_use_id":"t1","content":"Finished"},
                {"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"없음"}]}]}}),
            json!({"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"하위"}]}}),
            json!({"type":"user","uuid":"u3","message":{"content":"<command-name>/clear</command-name><command-args></command-args>"}}),
            json!({"type":"user","uuid":"u4","message":{"content":"<system-reminder>x</system-reminder>"}}),
            json!({"type":"assistant","uuid":"a2","message":{"content":[{"type":"text","text":"끝났습니다."}]}}),
        ];
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(&path, text).unwrap();
        let messages = read_transcript(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let texts: Vec<&str> = messages.iter().map(|message| message.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "빌드해 줘",
                "빌드합니다.",
                "Bash · cargo build\ncargo build\n--release\n\n결과\nFinished",
                "Read · C:/a.rs · 오류\n\n오류\n없음",
                "/clear",
                "끝났습니다.",
            ]
        );
        assert!(messages[2].is_tool() && messages[3].is_tool());
        assert!(messages[2].native_message_id.is_none());
        assert_eq!(messages[5].native_message_id.as_deref(), Some("a2"));
        let room = Room {
            messages,
            ..Default::default()
        };
        assert!(!recent(&room).contains("cargo build"));
    }
}
