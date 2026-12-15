use ocm::{tr, trf};
use ocm::{
    Result, agents, context,
    store::{self, BridgeRequest, Location, Message, Room},
};
use std::{
    fs,
    io::{self, Read},
    thread,
    time::{Duration, Instant},
};

fn show(room: &Room, messages: impl Iterator<Item = Message>) {
    println!("# {}\n{}\n", room.title, room.cwd.display());
    for message in messages {
        let from = room.name(&message.from);
        let from = match message.source.as_deref() {
            Some("dot") => format!("{from} · DOT"),
            Some("codex_app") => trf!("{from} · Codex 앱", "{from} · Codex app"),
            _ => from.into(),
        };
        let route = message
            .to
            .as_deref()
            .map(|to| format!("{from} → {}", room.name(to)))
            .unwrap_or(from);
        println!("[{route}] {}\n", message.text);
    }
}

fn main() {
    ocm::platform::prepare();
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let location = Location::new(ocm::desktop_root());
    let saved = location.read().ok().and_then(|state| state.language);
    ocm::lang::set(ocm::lang::choose(saved.as_deref(), &location.root));
    let verb = args.first().map(String::as_str).unwrap_or("help");
    if ![
        "rooms", "read", "send", "login", "terminal", "auth", "sessions", "duo",
    ]
    .contains(&verb)
    {
        println!("{}", trf!(
            "OCM 로컬 연결\nocm-cli rooms\nocm-cli read <방 ID>\nocm-cli send <방 ID> [--source dot|codex_app] \"메시지\"\nocm-cli login\nocm-cli terminal <방 ID>\nocm-cli duo <폴더> [--turns 10] [--first codex|claude] [--check \"명령\"] [--save 기록.json] [--resume 기록.json] \"목표\"", "OCM local connection\nocm-cli rooms\nocm-cli read <chat ID>\nocm-cli send <chat ID> [--source dot|codex_app] \"message\"\nocm-cli login\nocm-cli terminal <chat ID>\nocm-cli duo <folder> [--turns 10] [--first codex|claude] [--check \"command\"] [--save record.json] [--resume record.json] \"goal\""
        ));
        return Ok(());
    }
    let state = match location.read() {
        Ok(state) => state,
        Err(_) if ["login", "auth", "sessions", "duo"].contains(&verb) && !location.file().exists() => {
            store::State::default()
        }
        Err(error) => return Err(error),
    };
    ocm::billing::set(&state.billing, &location.data);
    if verb == "rooms" {
        for room in state.rooms.iter().filter(|room| room.deleted_at.is_none()) {
            println!("{}  {}", room.id, room.title);
        }
        return Ok(());
    }
    if verb == "sessions" {
        for session in context::native_sessions() {
            println!("{}  {}", session.id, session.title);
        }
        return Ok(());
    }
    if verb == "login" || verb == "auth" {
        let (agents, _) = agents::discover(&location.root, &state.commands);
        let claude = agents.iter().find(|agent| agent.id == "claude");
        if verb == "auth" {
            println!("{}", agents::auth(claude));
            return Ok(());
        }
        let wait_on_error = args.get(1).is_some_and(|arg| arg == "--wait-on-error");
        let result = login(claude, &location.root);
        if let Err(error) = &result
            && wait_on_error
        {
            eprintln!("{}", trf!("\n{error}\nEnter를 눌러 로그인 창을 닫으세요.", "\n{error}\nPress Enter to close the sign-in window."));
            let _ = io::stdin().read_line(&mut String::new());
        }
        return result;
    }
    if verb == "duo" {
        return duo(&location, &state, &args[1..]);
    }
    let id = args.get(1).ok_or(tr("채팅방 ID를 지정해 주세요.", "Give a chat ID."))?;
    let room = state
        .rooms
        .iter()
        .find(|room| room.id == *id && room.deleted_at.is_none())
        .ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
    if verb == "terminal" {
        let (agents, _) = agents::discover(&location.root, &state.commands);
        let claude = agents
            .iter()
            .find(|agent| agent.id == "claude")
            .ok_or(tr("Claude Code CLI를 찾을 수 없습니다.", "Claude Code CLI not found."))?;
        return agents::interactive(claude, &room.cwd, room.session_id.as_deref(), false);
    }
    if verb == "read" {
        let first = room.messages.len().saturating_sub(24);
        show(room, room.messages[first..].iter().cloned());
        return Ok(());
    }
    let mut rest = &args[2..];
    let source = if rest.first().map(String::as_str) == Some("--source") {
        let value = rest
            .get(1)
            .filter(|source| ["dot", "codex_app"].contains(&source.as_str()))
            .ok_or(tr("출처를 dot 또는 codex_app으로 지정해 주세요.", "The source must be dot or codex_app."))?;
        rest = &rest[2..];
        Some(value.clone())
    } else {
        None
    };
    let mut text = rest.join(" ");
    if text == "-" {
        text.clear();
        io::stdin().take(100_000).read_to_string(&mut text)?;
    }
    if text.trim().is_empty() || text.chars().count() > 8000 {
        return Err(tr("메시지를 1~8,000자로 입력해 주세요.", "Messages must be 1 to 8,000 characters.").into());
    }
    fs::create_dir_all(location.inbox())?;
    let request = BridgeRequest {
        id: store::id(),
        room_id: id.clone(),
        text,
        source,
    };
    let error_file = location.inbox().join(format!("{}.error", request.id));
    store::write_json(
        &location.inbox().join(format!("{}.json", request.id)),
        &request,
    )?;
    let until = Instant::now() + Duration::from_secs(900);
    while Instant::now() < until {
        if error_file.is_file() {
            let reason = store::read_json::<String>(&error_file)?;
            let _ = fs::remove_file(error_file);
            return Err(reason.into());
        }
        let stored = location.read()?;
        let room = stored
            .rooms
            .iter()
            .find(|room| room.id == *id && room.deleted_at.is_none())
            .ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
        if let Some(run) = room.completed_runs.iter().find(|run| run.id == request.id) {
            show(
                room,
                room.messages
                    .iter()
                    .filter(|message| message.run_id.as_deref() == Some(&request.id))
                    .cloned(),
            );
            if run.status != "completed" {
                return Err(trf!("OCM 작업 상태 · {}", "OCM task status · {}", run.status).into());
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(600));
    }
    println!("{}", trf!(
        "요청을 기록했습니다. 결과는 OCM 앱에서 확인해 주세요. 작업 ID {}", "Request recorded. See the result in the OCM app. Task ID {}",
        request.id
    ));
    Ok(())
}

fn login(claude: Option<&agents::Agent>, root: &std::path::Path) -> Result<()> {
    let claude = claude
        .filter(|agent| agent.executable.is_some())
        .ok_or(tr("Claude Code CLI를 찾을 수 없습니다.", "Claude Code CLI not found."))?;
    if agents::auth(Some(claude)) != "ready" {
        println!("{}", trf!(
            "브라우저에서 Claude Code 로그인을 진행하세요. 인증 코드가 표시되면 이 터미널에 붙여넣고 Enter를 누르세요.\n", "Sign in to Claude Code in the browser. If a code appears, paste it into this terminal and press Enter.\n"
        ));
        agents::interactive(claude, root, None, true)?;
        if agents::auth(Some(claude)) != "ready" {
            return Err(tr("Claude Code CLI에 로그인 정보가 저장되지 않았습니다. 위의 터미널 메시지를 확인해 주세요.", "The Claude Code CLI did not save the sign-in. Check the terminal messages above.").into());
        }
    }
    println!("{}", trf!("Claude Code CLI 로그인이 확인됐습니다.", "Claude Code CLI is signed in."));
    Ok(())
}

/// OCM 창 없이 공동 개발을 실행하고 편지를 터미널에 보여 준다.
fn duo(location: &Location, state: &store::State, args: &[String]) -> Result<()> {
    let cwd = ocm::usable_path(args.first().ok_or(tr("폴더를 지정해 주세요.", "Give a folder."))?.as_ref())?;
    let mut room = Room::new(tr("공동 개발 시험", "Joint development test").into(), cwd);
    room.duo.on = true;
    let mut save = None;
    let mut setup = false;
    // 시험용: 모든 작업 종류를 가장 싼 모델로, 몇 초 뒤 말을 넣고 지금 보내기를 누른다.
    let mut cheap = false;
    let mut cut_after: Option<(u64, String)> = None;
    let mut goal = Vec::new();
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        if !arg.starts_with("--") {
            goal.push(arg.clone());
            continue;
        }
        let value = rest
            .next()
            .cloned()
            .ok_or_else(|| trf!("{arg} 뒤에 값이 필요합니다.", "{arg} needs a value."))?;
        match arg.as_str() {
            "--turns" => room.duo.turns = value.parse()?,
            "--minutes" => room.duo.minutes = value.parse()?,
            "--floor" => room.duo.floor = value.parse()?,
            "--first" => room.duo.first = value,
            "--check" => room.duo.check = value,
            "--title" => room.title = value,
            "--resume" => {
                let duo = room.duo.clone();
                room = store::read_json(std::path::Path::new(&value))?;
                room.duo = duo;
                room.run = None;
            }
            "--setup" => setup = value == "on",
            "--cheap" => cheap = value == "on",
            "--cut-after" => {
                let (seconds, note) = value.split_once(':').ok_or("--cut-after 초:말")?;
                cut_after = Some((seconds.parse()?, note.to_owned()));
            }
            "--save" => save = Some(std::path::PathBuf::from(value)),
            _ => return Err(trf!("알 수 없는 옵션입니다 · {arg}", "Unknown option · {arg}").into()),
        }
    }
    let goal = goal.join(" ");
    if goal.trim().is_empty() {
        return Err(tr("목표를 적어 주세요.", "Write a goal.").into());
    }
    let compiled = context::compile(&goal, &room, &state.rooms)?;
    let user = Message::new("user", goal);
    let user_id = user.id.clone();
    room.messages.push(user);
    let mut shown = room.messages.len();
    let (agents, _) = agents::discover(&location.root, &state.commands);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut tasks = state.tasks.clone();
    if cheap {
        for (kind, _, _) in store::tasks() {
            let (claude, codex) = store::TaskRule::level(0);
            let owner = store::TaskRule::preset(kind).owner;
            tasks.insert(kind.into(), store::TaskRule { owner, claude, codex });
        }
    }
    let notes: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let cut: std::sync::Arc<std::sync::atomic::AtomicBool> = Default::default();
    if let Some((seconds, note)) = cut_after {
        let (notes, cut) = (notes.clone(), cut.clone());
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_secs(seconds));
            if let Ok(mut list) = notes.lock() {
                list.push(note);
            }
            cut.store(true, std::sync::atomic::Ordering::Release);
            eprintln!("[{seconds}초] 말을 넣고 지금 보내기를 눌렀습니다");
        });
    }
    let job = agents::Job {
        room,
        agents,
        compiled,
        id: store::id(),
        user_id,
        prompt_dir: location.data.join("prompts"),
        stop: Default::default(),
        tx,
        tasks,
        duo: (!setup).then(|| agents::Duo {
            notes,
            cut,
            claude_limits: state.claude_limits.clone(),
        }),
        setup,
    };
    thread::spawn(move || job.execute());
    let start = Instant::now();
    for event in rx {
        let (room, done) = match event {
            agents::Event::Stored(room) => (room, false),
            agents::Event::Done(room) => (room, true),
            _ => continue,
        };
        for message in &room.messages[shown..] {
            let to = message
                .to
                .as_deref()
                .map(|to| format!(" → {}", room.name(to)))
                .unwrap_or_default();
            println!("{}", trf!(
                "\n=== [{}초] {}{to} {}\n{}", "\n=== [{}s] {}{to} {}\n{}",
                start.elapsed().as_secs(),
                room.name(&message.from),
                message.work.as_deref().unwrap_or_default(),
                message.text
            ));
        }
        shown = room.messages.len();
        if let Some(path) = &save {
            store::write_json(path, &room)?;
        }
        if done {
            break;
        }
    }
    Ok(())
}
