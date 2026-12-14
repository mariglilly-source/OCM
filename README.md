# OCM · Open Collaboration Manager

English | [한국어](README.ko.md)

OCM is a Windows desktop app that puts Claude Code and Codex in the same chat. Ask Claude and it can hand tasks to Codex, or let the two take turns on one project and read the letters they write to each other. It is written in Rust with egui and runs the CLIs you already have installed.

![OCM](assets/screenshot.png)

## Requirements

- Windows 10 or 11
- [Claude Code](https://claude.com/product/claude-code), signed in
- [Codex CLI](https://openai.com/codex/) for delegation and joint development
- Optional: FFmpeg (`ffmpeg`, `ffprobe`, `ffplay`) to preview video and audio

OCM contains neither CLI. Usage counts against your own Claude and ChatGPT plans.

## What it does

- **One chat, two AIs.** Claude leads, delegates to Codex when useful, and reviews what comes back.
- **Joint development.** Give a goal and the two AIs work in turns, sharing a board file and writing letters. You can set the number of turns, a time limit, a usage floor and a command that must succeed before the work counts as done. In a Git repository each turn leaves a restore point under `refs/ocm/`, without touching your branches.
- **Status at a glance.** A red dot means working, orange means it needs your decision, blue means finished and unread.
- **Approvals and questions.** When Claude wants to use a tool that is not allowed yet, or asks you to choose, a card appears in the chat.
- **Work steps and previews.** See which files were edited and which commands ran. Images, video, PDF, text, PPTX and DOCX (text only) open in a side panel.
- **Image markup.** Click an attached image to draw on it before sending.
- **Models by task type.** Pick which AI handles planning, coding, review, images and so on, and at what quality.
- **Context and usage.** The input box shows how full the context is, and the sidebar shows the usage left on both plans.
- **Real terminal (beta).** Run Claude Code itself inside the chat window.
- **English and Korean.** Switch under Settings → Language. The instructions sent to the AIs follow the same setting.

## Install

Run `OCM-Setup-<version>.exe`, which the last command under [Build](#build) makes. The default location is `%LOCALAPPDATA%\Programs\OCM`. Running a newer installer on the same folder updates it. Uninstalling keeps the `.orchestra` folder that holds your chats.

To sign in to Claude, open **Settings → Connection settings → Sign in to Claude** and follow the terminal.

## Useful input

| Input | Action |
| --- | --- |
| `/` | Claude commands, installed skills and OCM commands |
| `@path`, `@"path with spaces"` | Reference a file or folder |
| `.@session("name or ID")` | Add the recent conversation of another chat or a local Claude session |
| `/resume`, `/rename`, `/fork`, `/cd`, `/clear` | Manage the chat |

## Command line

```powershell
.\ocm-cli.exe rooms
.\ocm-cli.exe read <chat ID>
.\ocm-cli.exe send <chat ID> --source codex_app "Continue the previous work"
.\ocm-cli.exe duo <folder> --turns 10 --check "npm test" "goal"
```

`send` needs OCM to be running. `duo` runs joint development without a window.

## Your data

Chats are stored on your PC in `.orchestra/rooms.json` next to the program, and results in the `orchestra-output` folder of each project. OCM has no server of its own. What you send goes to Anthropic and OpenAI through their CLIs, and OCM asks npm whether a newer Claude Code or Codex is available.

Permission modes matter: **Allow everything** lets Claude run commands and delete files without asking. Codex runs without approval prompts, inside its own sandbox that can write to the project folder.

## Build

You need Rust 1.90 or later, the MSVC build tools and the Windows SDK.

```powershell
cargo test
cargo build --release --locked
powershell -File tools\make-installer.ps1
```

The last command writes the installer to `dist\`. Interface text sits next to the code in both languages, as `tr("한국어", "English")` and `trf!(...)`; see `src/lang.rs`. Code comments are in Korean.

## License

[MIT](LICENSE). The license covers the code, not the STUDIO MUEIL name and symbol, which belong to STUDIO MUEIL.

- Pretendard is licensed under the [SIL Open Font License 1.1](assets/fonts/OFL.txt).
- Claude and Codex are names of Anthropic and OpenAI. OCM is not affiliated with either company.
