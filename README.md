# OCM · Open Collaboration Manager

English | [한국어](README.ko.md)

OCM is a desktop app for Windows and macOS that puts Claude Code and Codex in the same chat. Ask Claude and it can hand tasks to Codex, or let the two take turns on one project and read the letters they write to each other. It is written in Rust with egui and runs the CLIs you already have installed.

**The goal is to keep a large project moving.** Claude and Codex build it together, check each other's work and hand it back and forth, so you do not have to write every next prompt yourself.

> [!WARNING]
> **Joint development can use a lot of your plan.** One message from you can start up to 20 turns by default, and the usage floor that stops it early is **off** until you set it. Read [Usage and cost](#usage-and-cost) before your first long run.

![OCM](assets/screenshot.png)

## Requirements

- Windows 10 or 11, or macOS 13 or later on an Intel or Apple silicon Mac
- [Claude Code](https://claude.com/product/claude-code), signed in
- [Codex CLI](https://openai.com/codex/) for delegation and joint development
- Optional: FFmpeg (`ffmpeg`, `ffprobe`, `ffplay`) to preview video and audio

On Windows, give each chat a project folder, not a whole drive such as `E:\`. Codex cannot run commands when the working folder is a drive root.

OCM contains neither CLI. Usage counts against your own Claude and ChatGPT plans.

## What it does

- **One chat, two AIs.** Claude leads, delegates to Codex when useful, and reviews what comes back.
- **Joint development.** Give a goal and the two AIs work in turns, sharing a board file and writing letters. You can set the number of turns, a time limit, a usage floor and a command that must succeed before the work counts as done. In a Git repository each turn leaves a restore point under `refs/ocm/`, without touching your branches.
- **Status at a glance.** A red dot means working, orange means it needs your decision, blue means finished and unread.
- **Approvals and questions.** When Claude wants to use a tool that is not allowed yet, or asks you to choose, a card appears in the chat.
- **Desktop control goes to Codex.** Claude Code cannot use computer use when another program runs it, so OCM tells Claude to hand on-screen work in PC programs (launchers, installers, editors) to Codex with the task kind *Desktop control*. Codex uses the computer use feature of the Codex app, which must be running.
- **Work steps and previews.** See which files were edited and which commands ran. Images, video, PDF, text, PPTX and DOCX (text only) open in a side panel. Files, folders and links in a reply are underlined and open when clicked, and they also appear as cards side by side under the reply, each showing its folder. When an image is open, the left and right arrow keys step through the other images in the same folder.
- **Image markup.** Click an attached image to draw on it before sending. Right-click an attached image, the markup canvas or an image in the side panel to **Copy image** or **Save as**; from the markup canvas the drawing comes along.
- **Send a note now.** During joint development, a note you type waits for the next turn. Press **Send now** next to it to cut the current turn; the same AI picks the note up in the same conversation and carries on.
- **Chrome and video.** Claude works in your signed-in Chrome through the Claude in Chrome extension; Codex run by OCM cannot reach the Chrome extension. Codex's video tool watches video files on this PC, so for a YouTube link Claude downloads the file with `yt-dlp` first. The Codex app records program approvals per conversation, so if OCM's Codex reports "Computer Use was not approved", set that program to **Always allow** in the Codex app.
- **Automatic updates.** OCM checks the GitHub releases when it starts and every six hours. When a newer version exists, an **Update OCM** button appears at the bottom of the sidebar. On Windows it downloads the installer, swaps only `OCM.exe` and `ocm-cli.exe`, and restarts; chats and settings stay. On macOS it opens the downloaded disk image for you to move into Applications. Set `OCM_NO_UPDATE_CHECK` to turn the check off.
- **Models by task type.** Pick which AI handles planning, coding, review, images and so on, and at what quality.
- **Context and usage.** The input box shows how full the context is, and the sidebar shows the usage left on both plans.
- **Real terminal (beta).** Run Claude Code itself inside the chat window.
- **English and Korean.** Switch under Settings → Language. The instructions sent to the AIs follow the same setting.

## Install

Download the file for your system from [Releases](https://github.com/mariglilly-source/OCM/releases/latest).

### Windows

Run `OCM-Setup-<version>.exe`. It is not code-signed, so SmartScreen may warn you; choose **More info → Run anyway**. The default location is `%LOCALAPPDATA%\Programs\OCM`. Running a newer installer on the same folder updates it. Uninstalling keeps the `.orchestra` folder that holds your chats.

### macOS

Open `OCM-<version>-mac.dmg` and drag OCM to Applications. One app runs natively on both Intel and Apple silicon.

The app is not notarized by Apple, so macOS blocks it the first time. Open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. You only do this once per version.

### Sign in

To sign in to Claude, open **Settings → Connection settings → Sign in to Claude** and follow the terminal.

## How the two AIs work together

- **They take turns.** Only one AI works at a time, so they never edit the same file at once. Each turn ends with a letter to the other AI, and a shared board file keeps the goal, owners and finished work.
- **Each AI keeps one conversation.** OCM does not create a session or a sub-agent per model. When the task type changes, OCM resumes the same conversation with the model you picked for that type.
- **Long conversations are moved.** When a conversation passes about 150,000 tokens, or 90,000 when the cache cannot be reused (a different model, or an hour of rest), OCM starts a new one. It hands over the goal, the board and the latest letters.
- **Images and website copy are the exception.** Each of those tasks runs in a new conversation, and only the result comes back.
- **You choose who receives your message.** Click the name in the input box to send to Claude or Codex. In joint development the chosen AI starts, and when an AI asks you something, your answer goes back to that AI.
- **In a normal chat, Claude leads.** It can hand up to four tasks per request to Codex. Each handoff starts a new Codex session.
- **Finished sessions are put away.** Codex sessions opened for one task are archived in Codex once the result is in the chat, so they leave the Codex app's list. They are not deleted. Claude keeps no record of one-task conversations. Deleting a chat in OCM for good also deletes its Codex sessions.
- **Chats run in parallel.** Each chat runs its own work, so you can fork a chat, even while it is working, and give the fork a different job. A fork uses the same folder, so split the files between them. Every chat that runs uses your plan at the same time.
- **The CLIs may do more on their own.** Claude Code and Codex can start their own sub-agents while they work. OCM's model table does not control those, but the working line shows how many are running next to the model in use.

A joint run stops when both AIs agree the work is done and your check command succeeds, or when it reaches the turn limit (20), the time limit for one turn (120 minutes) or your usage floor. It also stops when an AI needs your decision, when an error occurs or when a plan runs out. OCM does not resume by itself after a limit resets; send the next instruction to continue.

## Usage and cost

OCM is free, but everything the AIs do counts against your own Claude and ChatGPT plans. If you signed in to a CLI with an API key, you pay per token. Joint development uses more than asking one AI once, because:

- every step sends the conversation so far again. The CLIs reuse most of it from cache, which costs less but is not free, and OCM limits how long it can grow;
- two AIs read the same files and check each other's work, and both must confirm the end;
- planning, coding and review start on the **Best** quality, which uses the largest models;
- changing models inside one conversation usually means the new model cannot reuse the cached part and has to read it again. Before each Claude turn OCM compares that reread with what the cheaper model would save, using the public API prices and the size of the conversation. If switching costs more, it keeps the previous model and says so in the chat. This is plain arithmetic in OCM and uses no AI. Moving up to a better model is never held back, and Codex is not checked because its prices are not built in.

To keep it under control:

1. Set **Usage floor** in the joint development menu. It is off by default. Claude's figure is known only after its CLI reports it, so treat this as a safety net and not an exact cap.
2. Start with a few turns, look at the result, then raise the limit.
3. Give a check command such as `npm test`, so finished work is recognized.
4. Lower the quality in **Models by task type**. Fewer different models per AI also means less rereading.
5. Start a new chat for a new goal.

### Subscription or API credits

In **Connection settings**, choose for each AI whether work uses its subscription or API credits. The choice applies only to the runs OCM starts; your sign-ins in the Claude and Codex apps stay as they are.

- **Claude:** uses a saved Anthropic API key, or else the Console account you signed in to with `ant auth login`. OCM hides the subscription sign-in for that run only, so settings and chat history stay shared. The cost of each run appears in its work steps.
- **Codex:** uses a saved OpenAI API key.
- **Keys** are not written to the OCM history file. On Windows they are encrypted for your Windows account; on macOS they go to the Keychain.
- **Cache:** with an API key Claude Code keeps its prompt cache for 5 minutes, so it is often gone by the time the other AI finishes its turn. OCM keeps it for an hour on continuing conversations. Writing to that cache costs more once, and each later reread costs a small part of the normal input price, so it pays off from the first reuse. One-off conversations keep the 5-minute cache.
- The input box shows **API** next to an AI that is billed to API credits. The usage bars in the sidebar only track the subscription.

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

On macOS the command is `/Applications/OCM.app/Contents/MacOS/ocm-cli`.

`send` needs OCM to be running. `duo` runs joint development without a window.

## Your data

Chats are stored on your PC in `.orchestra/rooms.json` next to the program on Windows, or in `~/Library/Application Support/OCM` on macOS, and results in the `orchestra-output` folder of each project. OCM has no server of its own. What you send goes to Anthropic and OpenAI through their CLIs, and OCM asks npm whether a newer Claude Code or Codex is available.

Permission modes matter: **Allow everything** lets Claude run commands and delete files without asking. Codex runs without approval prompts, inside its own sandbox that can write to the project folder.

## Build

You need Rust 1.90 or later. On Windows, add the MSVC build tools and the Windows SDK; on macOS, the Xcode command line tools.

```powershell
cargo test
cargo build --release --locked
powershell -File tools\make-installer.ps1
```

The last command writes the installer to `dist\`. On macOS, run `bash tools/make-mac-app.sh` to make the DMG. Differences between the systems live in `src/platform.rs`. Interface text sits next to the code in both languages, as `tr("한국어", "English")` and `trf!(...)`; see `src/lang.rs`. Code comments are in Korean.

## License

[MIT](LICENSE). The license covers the code, not the STUDIO MUEIL name and symbol, which belong to STUDIO MUEIL.

- Pretendard is licensed under the [SIL Open Font License 1.1](assets/fonts/OFL.txt).
- Claude and Codex are names of Anthropic and OpenAI. OCM is not affiliated with either company.
