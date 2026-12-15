use crate::{tr, trf};
use crate::{Result, open_native, quiet, store::Output, usable_path};
use image::{DynamicImage, ImageReader, RgbaImage};
use regex::Regex;
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Cursor, Read},
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
    sync::LazyLock,
};
use url::Url;

pub const MAX_ATTACHMENTS: usize = 8;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_PREVIEW: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Web,
    File,
}

pub fn kind(path: &Path) -> Kind {
    match extension(path).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Kind::Image,
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "wmv" | "mpeg" | "mpg" | "m3u8" => {
            Kind::Video
        }
        _ => Kind::File,
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase()
}

#[derive(Clone)]
pub enum Attachment {
    File(PathBuf),
    Clipboard(RgbaImage),
    /// 마커로 표시한 이미지. 원래 파일 이름을 바탕으로 PNG로 저장한다.
    Marked { name: String, image: RgbaImage },
}

impl Attachment {
    pub fn name(&self) -> String {
        match self {
            Self::Clipboard(_) => tr("붙여넣은 이미지.png", "pasted image.png").into(),
            Self::File(path) => file_name(path),
            Self::Marked { name, .. } => name.clone(),
        }
    }

    /// 화면에 미리 보여 줄 수 있는 이미지인지.
    pub fn is_image(&self) -> bool {
        match self {
            Self::File(path) => kind(path) == Kind::Image,
            _ => true,
        }
    }

    /// 마크업 편집기에 넣을 원본 이미지.
    pub fn image(&self) -> Result<RgbaImage> {
        match self {
            Self::Clipboard(image) | Self::Marked { image, .. } => Ok(image.clone()),
            Self::File(path) => {
                let file = File::open(usable_path(path)?)?;
                if file.metadata()?.len() > MAX_FILE {
                    return Err(tr("이미지 파일이 너무 큽니다.", "The image file is too large.").into());
                }
                Ok(decode(std::io::BufReader::new(file))?.into_rgba8())
            }
        }
    }
}

/// 마크업한 이미지의 파일 이름: `원래이름-표시.png`.
pub fn marked_name(name: &str) -> String {
    let stem = Path::new(name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr("이미지", "image").into());
    let stem = stem
        .strip_suffix("-표시")
        .or_else(|| stem.strip_suffix("-marked"))
        .unwrap_or(&stem)
        .to_owned();
    trf!("{stem}-표시.png", "{stem}-marked.png")
}

/// 미리보기 프레임. GIF는 최대 120프레임까지 애니메이션으로, 나머지는 한 장으로 돌려준다.
/// 두 번째 값은 프레임 표시 시간(밀리초)이다.
pub fn preview_frames(target: &Target, kind: Kind) -> Result<Vec<(RgbaImage, u32)>> {
    if let Target::Local(path) = target {
        if extension(path) == "gif" {
            if let Ok(frames) = gif_frames(path, 1100, 760) {
                if !frames.is_empty() {
                    return Ok(frames);
                }
            }
        }
    }
    Ok(vec![(preview(target, kind)?, 0)])
}

pub fn gif_frames(path: &Path, width: u32, height: u32) -> Result<Vec<(RgbaImage, u32)>> {
    use image::AnimationDecoder;
    let file = File::open(usable_path(path)?)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(tr("GIF 파일이 너무 큽니다.", "The GIF file is too large.").into());
    }
    let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file))?;
    let mut output = Vec::new();
    for frame in decoder.into_frames().take(120) {
        let frame = frame?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay = (numer / denom.max(1)).max(20);
        let image = shrink(DynamicImage::ImageRgba8(frame.into_buffer()), width, height);
        output.push((image.into_rgba8(), delay));
    }
    Ok(output)
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_else(|| path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn stage(parent: &Path, message: &str, attachments: &[Attachment]) -> Result<Vec<Output>> {
    if attachments.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(parent)?;
    let folder = usable_path(parent)?.join(message);
    fs::create_dir(&folder)?;
    let mut files = Vec::new();
    let result = (|| {
        for (index, attachment) in attachments.iter().enumerate() {
            let name = attachment.name();
            let path = folder.join(format!("{:02}-{}", index + 1, name.replace(',', "_")));
            // Record the destination before writing so a failed copy is also rolled back.
            files.push(Output {
                id: crate::store::id(),
                image: !matches!(attachment, Attachment::File(_)) || kind(&path) == Kind::Image,
                name,
                path: path.clone(),
                folder: folder.clone(),
                message_id: message.into(),
            });
            match attachment {
                Attachment::File(source) => {
                    let source = usable_path(source)?;
                    if !source.is_file() {
                        return Err(tr("첨부 파일을 찾을 수 없습니다.", "Attached file not found.").into());
                    }
                    std::io::copy(&mut File::open(source)?, &mut File::create(path)?)?;
                }
                Attachment::Clipboard(image) | Attachment::Marked { image, .. } => {
                    image.save(path)?
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        discard_staged(&files);
        return Err(error);
    }
    Ok(files)
}

pub fn discard_staged(files: &[Output]) {
    for file in files {
        let _ = fs::remove_file(&file.path);
    }
    if let Some(first) = files.first() {
        let _ = fs::remove_dir(&first.folder);
    }
}

pub(crate) fn decode(reader: impl std::io::BufRead + std::io::Seek) -> Result<DynamicImage> {
    let mut decoder = ImageReader::new(reader).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(120_000_000);
    decoder.limits(limits);
    Ok(decoder.decode()?)
}

pub(crate) fn shrink(image: DynamicImage, width: u32, height: u32) -> DynamicImage {
    if image.width() > width || image.height() > height {
        image.thumbnail(width, height)
    } else {
        image
    }
}

pub fn vision_jpeg(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(tr("이미지 파일이 너무 큽니다.", "The image file is too large.").into());
    }
    let rgb = shrink(decode(std::io::BufReader::new(file))?, 1536, 1536).into_rgb8();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 87).encode_image(&rgb)?;
    Ok(bytes)
}

pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let at = |index: usize| *part.get(index).unwrap_or(&0) as usize;
        let whole = at(0) << 16 | at(1) << 8 | at(2);
        for index in 0..4 {
            output.push(if index <= part.len() {
                LETTERS[whole >> (18 - 6 * index) & 63] as char
            } else {
                '='
            });
        }
    }
    output
}

pub fn web_url(value: &str) -> Option<Url> {
    if value.chars().any(char::is_control) {
        return None;
    }
    Url::parse(value).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Local(PathBuf),
    Web(Url),
}

impl Target {
    pub fn address(&self) -> String {
        match self {
            Self::Local(path) => path.display().to_string(),
            Self::Web(url) => url.as_str().into(),
        }
    }
    pub fn open(&self) -> Result<()> {
        match self {
            Self::Web(url) => open_native(url.as_str()),
            Self::Local(path) => open_local(path),
        }
    }

    pub fn preview_on_request(&self) -> bool {
        match self {
            Self::Web(_) => true,
            Self::Local(path) => matches!(path.components().next(),
                Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))),
        }
    }
}

pub fn open_local(path: &Path) -> Result<()> {
    let path = usable_path(path)?;
    if path.is_dir() {
        return open_native(path);
    }
    if path.is_file()
        && (kind(&path) != Kind::File
            || matches!(
                extension(&path).as_str(),
                "txt"
                    | "md"
                    | "log"
                    | "json"
                    | "rs"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "xml"
                    | "ts"
                    | "tsx"
                    | "jsx"
                    | "css"
                    | "ini"
                    | "csv"
                    | "pdf"
                    | "zip"
                    | "7z"
                    | "docx"
                    | "xlsx"
                    | "pptx"
                    | "html"
                    | "htm"
                    | "svg"
                    | "mp3"
                    | "wav"
                    | "m4a"
                    | "flac"
                    | "ogg"
                    | "webp"
                    | "ico"
                    | "tif"
                    | "tiff"
                    | "avif"
            ))
    {
        return open_native(path);
    }
    reveal(&path)
}

pub fn reveal(path: &Path) -> Result<()> {
    let path = usable_path(path)?;
    if path.is_dir() {
        return open_native(path);
    }
    crate::platform::reveal(&path)
}

fn local_path(cwd: &Path, value: &str, markdown: bool) -> Option<PathBuf> {
    if value.starts_with("file:") {
        let path = Url::parse(value).ok()?.to_file_path().ok()?;
        return local_path(cwd, path.to_str()?, false);
    }
    let decoded;
    let value = if markdown && value.contains('%') {
        decoded = percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .ok()?;
        decoded.as_ref()
    } else {
        value
    };
    let value = value
        .strip_prefix('/')
        .filter(|rest| {
            rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes().get(2) == Some(&b'/')
        })
        .unwrap_or(value);
    let value = value
        .rsplit_once(':')
        .filter(|(path, line)| {
            !line.is_empty()
                && line.bytes().all(|c| c.is_ascii_digit())
                && path
                    .rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|name| name.contains('.'))
        })
        .map_or(value, |(path, _)| path);
    let path = Path::new(value);
    if value.contains(['\0', '<', '>', '|', '*', '?']) || value.contains("://") {
        return None;
    }
    if path.is_absolute() {
        return match path.components().next() {
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) => {
                Some(usable_path(path).unwrap_or_else(|_| path.to_path_buf()))
            }
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..)) => {
                Some(path.to_path_buf())
            }
            // `/`로 시작하는 말은 명령이나 웹 경로일 때가 많아 실제로 있는 것만 잇는다.
            Some(Component::RootDir) if cfg!(unix) => usable_path(path)
                .or_else(|_| usable_path(&cwd.join(value.trim_start_matches('/'))))
                .ok(),
            _ => None,
        };
    }
    if value.contains(':') || path.has_root() {
        return None;
    }
    // Check relative paths once when parsing the message. Plain words and code identifiers
    // should become links only if they refer to something in the project.
    usable_path(&cwd.join(path))
        .ok()
        .filter(|item| item.is_file() || item.is_dir())
}

pub struct Link {
    pub caption: String,
    pub target: Target,
    pub kind: Kind,
}

pub struct Content {
    pub text: String,
    pub links: Vec<Link>,
    /// 본문에 보이는 글자 그대로의 경로·주소와 그 대상. 본문 안에서 눌러 열 수 있게 한다.
    pub spans: Vec<(String, Target)>,
}

static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    let mut pattern = String::from(concat!(
        r#"(?P<fence>(?ms:^[ \t]*```[^\n]*\n.*?^[ \t]*```[^\n]*))"#,
        r#"|(?P<image>!)?\[(?P<caption>[^\]\n]*)\]\(\s*(?:<(?P<angle>[^>\n]+)>|(?P<destination>(?:[^()\n]|\([^()\n]*\))+))\)"#,
        r#"|`(?P<code>[^`\n]+)`|"(?P<quoted>[^"\n]+)""#,
        r#"|(?P<url>(?:https?://|file:///)[^\s<>"`]+)"#,
        r#"|(?P<drive>[A-Za-z]:[\\/][^\s<>"`|]+)"#,
        r#"|(?P<relative>(?:[\p{L}\p{N}._-]+[\\/])+[\p{L}\p{N}._-]+|[\p{L}\p{N}_-][\p{L}\p{N}._-]*\.[a-zA-Z0-9]{1,8})"#,
    ));
    if cfg!(unix) {
        // `/Users/이름/파일`처럼 `/`로 시작하는 경로.
        pattern = pattern.replace("(?P<drive>", r#"(?P<drive>/[^\s<>"`|/]+/[^\s<>"`|]+|"#);
    }
    Regex::new(&pattern).expect("채팅 링크 문법")
});

pub fn content(cwd: &Path, text: &str) -> Content {
    let mut result: Vec<Link> = Vec::new();
    let mut spans: Vec<(String, Target)> = Vec::new();
    let mut rendered = String::new();
    let mut cursor = 0;
    for part in LINKS.captures_iter(text) {
        if result.len() >= 16 {
            break;
        }
        let destination = part.name("angle").or_else(|| part.name("destination"));
        let value = destination
            .or_else(|| part.name("code"))
            .or_else(|| part.name("quoted"))
            .or_else(|| part.name("url"))
            .or_else(|| part.name("drive"))
            .or_else(|| part.name("relative"));
        let Some(value) = value else { continue };
        let mut value = if part.name("drive").is_some() {
            unquoted_drive_path(text, value)
        } else {
            value.as_str().trim()
        };
        if part.name("url").is_some()
            || part.name("drive").is_some()
            || part.name("relative").is_some()
        {
            value = value.trim_end_matches(['.', ',', ';', '!', '。', '，', ']', '}']);
            while value.ends_with(')') && value.matches(')').count() > value.matches('(').count() {
                value = &value[..value.len() - 1];
            }
        }
        // `E:\OCM으로`처럼 경로 뒤에 붙은 조사는, 그 경로가 실제로 없을 때만 떼어 낸다.
        if part.name("drive").is_some() && !Path::new(value).exists() {
            let hangul = |c: char| matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{3131}'..='\u{318E}');
            let trimmed = value.trim_end_matches(hangul);
            if trimmed.len() < value.len() && Path::new(trimmed).exists() {
                value = trimmed;
            }
        }
        if let Some((path, _title)) = value
            .split_once(" \"")
            .filter(|_| destination.is_some() && value.ends_with('"'))
        {
            value = path;
        }
        if value.is_empty() || value.starts_with('#') {
            continue;
        }
        let explicit_image = part.name("image").is_some();
        let (target, link_kind, default_name) = if let Some(url) = web_url(value) {
            let media = kind(Path::new(url.path()));
            let media = if explicit_image {
                Kind::Image
            } else if media == Kind::File {
                Kind::Web
            } else {
                media
            };
            let name = url.as_str().to_owned();
            (Target::Web(url), media, name)
        } else if let Some(path) = local_path(cwd, value, destination.is_some()) {
            let media = if explicit_image {
                Kind::Image
            } else {
                kind(&path)
            };
            let name = file_name(&path);
            (Target::Local(path), media, name)
        } else {
            continue;
        };
        let caption = part
            .name("caption")
            .map(|label| label.as_str())
            .filter(|label| !label.trim().is_empty())
            .unwrap_or(&default_name)
            .to_owned();
        if destination.is_some() {
            let matched = part.get(0).expect("match");
            rendered.push_str(&text[cursor..matched.start()]);
            rendered.push_str(&caption);
            cursor = matched.end();
        }
        let shown = if destination.is_some() { caption.as_str() } else { value };
        if !shown.trim().is_empty() && !spans.iter().any(|(text, _)| text == shown) {
            spans.push((shown.to_owned(), target.clone()));
        }
        if result.iter().any(|previous| previous.target == target) {
            continue;
        }
        result.push(Link {
            caption,
            target,
            kind: link_kind,
        });
    }
    rendered.push_str(&text[cursor..]);
    Content {
        text: rendered,
        links: result,
        spans,
    }
}

fn unquoted_drive_path<'a>(text: &'a str, first: regex::Match<'a>) -> &'a str {
    let tail = &text[first.start()..];
    let end = tail
        .find(['\n', '\r', '<', '>', '"', '\u{60}', '|'])
        .unwrap_or(tail.len())
        .min(400);
    let Some(line) = tail.get(..end) else {
        return first.as_str();
    };
    if line
        .get(first.len()..)
        .is_some_and(|suffix| suffix.starts_with(' '))
    {
        for length in std::iter::once(line.len())
            .chain(line.rmatch_indices(' ').map(|(index, _)| index))
            .take(24)
        {
            let candidate = line[..length]
                .trim_end_matches([' ', '.', ',', ';', '!', '。', '，', ')', ']', '}']);
            if candidate.len() <= first.len() {
                break;
            }
            if Path::new(candidate).exists() {
                return candidate;
            }
        }
    }
    first.as_str()
}

pub fn preview(target: &Target, kind: Kind) -> Result<RgbaImage> {
    let bytes = match target {
        Target::Local(path) if kind == Kind::Video => {
            let ffmpeg = crate::preview::tool("ffmpeg")
                .ok_or(tr("FFmpeg을 찾을 수 없습니다.", "FFmpeg not found."))?;
            let path = usable_path(path)?;
            let mut command = Command::new(ffmpeg);
            command
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-i",
                ])
                .arg(path)
                .args([
                    "-an",
                    "-sn",
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=420:260:force_original_aspect_ratio=decrease",
                    "-c:v",
                    "png",
                    "-f",
                    "image2pipe",
                    "pipe:1",
                ]);
            read_command(&mut command)?
        }
        Target::Local(path) => {
            let file = File::open(usable_path(path)?)?;
            if file.metadata()?.len() > MAX_FILE {
                return Err(tr("미리보기 파일이 너무 큽니다.", "The preview file is too large.").into());
            }
            return Ok(shrink(decode(std::io::BufReader::new(file))?, 1100, 760).into_rgba8());
        }
        Target::Web(url) => {
            let mut command = Command::new(crate::platform::curl());
            command.args([
                "-q",
                "--silent",
                "--fail",
                "--location",
                "--max-redirs",
                "3",
                "--max-time",
                "15",
                "--proto",
                "=https,http",
                "--proto-redir",
                "=https,http",
                "--max-filesize",
                "16777216",
                "--",
                url.as_str(),
            ]);
            read_command(&mut command)?
        }
    };
    if bytes.len() as u64 > MAX_PREVIEW {
        return Err(tr("미리보기 파일이 너무 큽니다.", "The preview file is too large.").into());
    }
    Ok(shrink(decode(Cursor::new(bytes))?, 1100, 760).into_rgba8())
}

pub(crate) fn read_command(command: &mut Command) -> Result<Vec<u8>> {
    let mut child = quiet(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("stdout")
        .take(MAX_PREVIEW + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_PREVIEW {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if !status.success() || bytes.len() as u64 > MAX_PREVIEW {
        return Err(tr("미리보기를 불러올 수 없습니다.", "Could not load the preview.").into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_particle_after_existing_path_is_not_part_of_the_link() {
        let dir = std::env::temp_dir().join(format!("ocm-link-{}", crate::store::id()));
        fs::create_dir_all(&dir).unwrap();
        let dir = usable_path(&dir).unwrap();
        let text = format!("파일을 모두 {}으로 옮겼고 {}로 갑니다", dir.display(), dir.join("없는폴더").display());
        let parsed = content(&dir, &text);
        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(&parsed.links[0].target, Target::Local(path) if path == &dir), "조사를 떼어 낸 실제 폴더");
        assert_eq!(parsed.links.len(), 1, "없는 경로는 링크로 만들지 않습니다");
    }

    #[test]
    fn recognizes_conversation_links_and_keeps_code_and_unsafe_links_inert() {
        let cwd = Path::new(env!("CARGO_MANIFEST_DIR"));
        let text = concat!(
            "![로고](assets/screenshot.png) 그리고 [프로젝트](src).\n",
            "[주소](https://example.com/page(2)) 및 https://example.com/demo.mp4.\n",
            "[명령](javascript:alert(1))\n",
            "~~~\n",
            "\"C:\\도구 설명\\결과.txt\" 및 [코드](/C:/작업/src/main.rs:24)\n",
            "~~~\n"
        )
        .replace("~~~", "\u{60}\u{60}\u{60}");
        let parsed = content(cwd, &text);
        assert_eq!(parsed.links.len(), 4);
        assert_eq!(parsed.links[0].caption, "로고");
        assert!(parsed.links[0].kind == Kind::Image);
        assert!(parsed.links[1].kind == Kind::File);
        assert_eq!(
            parsed.links[2].target.address(),
            "https://example.com/page(2)"
        );
        assert!(parsed.links[3].kind == Kind::Video);
        assert!(parsed.text.starts_with("로고 그리고 프로젝트."));
        assert!(parsed.text.contains("[명령](javascript:alert(1))"));
        assert!(web_url("https://anonymous@example.org/").is_none());
        assert!(web_url("https://example.org/\n").is_none());

        let folder = cwd.join("assets");
        let parsed = content(
            cwd,
            &format!("경로 {} 입니다.", folder.join("screenshot.png").display()),
        );
        assert_eq!(parsed.links.len(), 1);
        assert_eq!(
            parsed.links[0].target.address(),
            usable_path(&folder.join("screenshot.png"))
                .unwrap()
                .display()
                .to_string()
        );
        if cfg!(windows) {
            let parsed = content(cwd, "[코드](/C:/작업/src/main.rs:24)");
            assert_eq!(parsed.links[0].target.address(), "C:/작업/src/main.rs");
        } else {
            let file = folder.join("screenshot.png");
            let parsed = content(cwd, &format!("{} 를 보고 /theme dark, /없는/경로 는 무시", file.display()));
            assert_eq!(parsed.links.len(), 1);
            assert!(matches!(&parsed.links[0].target, Target::Local(path) if path == &usable_path(&file).unwrap()));
        }
    }

    #[test]
    fn stages_attachments_and_cleans_up_a_failed_copy() {
        let parent =
            std::env::temp_dir().join(format!("ocm-attachment-test-{}", crate::store::id()));
        let message = crate::store::id();
        let attachments = [Attachment::Clipboard(RgbaImage::from_pixel(
            24,
            20,
            image::Rgba([35, 73, 200, 255]),
        ))];
        let saved = stage(&parent, &message, &attachments).unwrap();
        let path = saved[0].open_path().unwrap();
        let bytes = vision_jpeg(&path).unwrap();
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 24);
        assert_eq!(base64(b"ocm"), "b2Nt");
        assert_eq!(base64(b"ocm1"), "b2NtMQ==");
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
        assert_eq!(saved[0].message_id, message);
        discard_staged(&saved);
        assert!(!path.exists());
        let invalid = [Attachment::File(parent.join("missing.png"))];
        assert!(stage(&parent, &message, &invalid).is_err());
        assert!(!parent.join(message).exists());
        fs::remove_dir(parent).unwrap();
    }
}
