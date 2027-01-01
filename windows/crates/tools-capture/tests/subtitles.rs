//! The subtitle checks from `Tests/ToolChecks/main.swift`, and Add Subtitles with a subtitle file.

mod common;

use common::*;
use toolshed_kit::{json, Ctx, Ui, Value};
use toolshed_tools_capture::subtitles::{self, Cue};
use toolshed_tools_capture::{add_subtitles, tools};

fn texts(s: &str) -> Vec<String> {
    subtitles::parse(s).into_iter().map(|c| c.text).collect()
}

#[test]
fn every_tool_is_registered() {
    let ids: Vec<&str> = tools().iter().map(|t| t.id).collect();
    assert_eq!(ids, ["record-screen", "record-audio", "download-video", "transcribe", "add-subtitles"]);
    for tool in tools() {
        match (tool.ui)() {
            Ui::Custom(c) => assert!(tool.call.is_some() && c.view == tool.id),
            Ui::Files(f) => {
                assert!(tool.each.is_some() && !f.options.is_empty());
                serde_json::to_string(&(tool.ui)()).unwrap();
            }
            Ui::Text(_) => panic!("no text tools here"),
        }
    }
}

#[test]
fn styling_is_dropped() {
    for (raw, shown) in [
        (r"{\an8}Up here", "Up here"),
        (r"{\an8}{\fad(200,200)\i1}A{\i0}B", "AB"),
        ("{y:i}Slanted", "Slanted"),
        ("{sighs} {Not a code}", "{sighs} {Not a code}"),
        ("Tom &amp; Jerry", "Tom & Jerry"),
        ("&quot;Hi&quot; it&#39;s &#x266A;&nbsp;me&hellip;", "\"Hi\" it's ♪\u{A0}me…"),
        ("R&D, AT&T &1; &; &&", "R&D, AT&T &1; &; &&"),
        ("&amp;lt;", "&lt;"),
        ("&lt;i&gt;", "<i>"),
        ("<i>a</i> <FONT color=\"#fff\">b</FONT> < i >c</ i>", "a b c"),
        ("one<br/>two", "one\ntwo"),
        ("I <3 you, 1 < 2 > 0", "I <3 you, 1 < 2 > 0"),
        ("<v.loud Ann Lee>Hey</v> <c.yellow.bg>you</c><00:00:01.500> there", "Hey you there"),
        ("Open --> Save", "Open --> Save"),
    ] {
        let got = texts(&format!("1\n00:00:01,000 --> 00:00:02,000\n{raw}\n"));
        assert_eq!(got, [shown], "{raw}");
    }
    assert!(texts("1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>&nbsp;</i>\n").is_empty());
}

#[test]
fn messy_files() {
    let messy = "\u{FEFF}00:00:01,000 --> 00:00:02,000 X1:1 X2:2\nOne\n2\n00:00:03,000 --> 00:00:04,000\nTwo\n\nmore\n1984\n\n3\n00:00:0x,000 --> 00:00:06,000\nbroken\n\n4\n0:00:07.5-->0:00:08\nFour";
    assert_eq!(texts(messy), ["One", "Two\nmore\n1984", "Four"]);
    assert_eq!(
        texts("1\r\r\n00:00:01,000 --> 00:00:02,000\r\r\nA\r\r\nB\r\r\n\r\r\n2\r\r\n00:00:03,000 --> 00:00:04,000\r\r\nC"),
        ["A\nB", "C"]
    );
    assert_eq!(texts("1\n00:00:01,000 --> 00:00:02,000\nA\n \n2\n00:00:03,000 --> 00:00:04,000\nB"), ["A", "B"]);
    let vtt = "\u{FEFF}WEBVTT - Title\nKind: captions\n\nSTYLE\n::cue { color: red }\n\nREGION\nid:a\n\nNOTE hidden\n\nintro\n00:01.000\t-->\t01:00:02.000\talign:start line:0\n<v Ann>Hi\n\nNOTE\nalso hidden\n\n00:03.000 --> 00:04.000\nBye";
    assert_eq!(subtitles::parse(vtt), [Cue::new(1.0, 3602.0, "Hi"), Cue::new(3.0, 4.0, "Bye")]);
    let time = "00:00:00.000 --> 00:00:01.000";
    let arrows = format!("WEBVTT\n\n-->\n{time}\ntext0\nfoo-->\n{time}\ntext1\n-->foo\n{time}\ntext2\n--->\n{time}\ntext3\n-->-->\n{time}\ntext4\n{time}\ntext5\n\n00:00:00.000 -a -->\n\n00:00:00.000 -- -->\n");
    assert_eq!(texts(&arrows), ["text0", "text1", "text2", "text3", "text4", "text5"]);
    // Inputs that should simply give nothing.
    for junk in ["", "-->", "WEBVTT", "1\n99999999999999999999:00 --> 1\nx", "00:00:01,000 --> 00:00:00,000\nback"] {
        assert!(subtitles::parse(junk).is_empty(), "{junk:?}");
    }
}

#[test]
fn writing_and_grouping() {
    let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i> there\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nTwo\r\nlines\r\n";
    assert_eq!(subtitles::parse(srt), [Cue::new(1.0, 2.5, "Hello there"), Cue::new(3.0, 4.0, "Two\nlines")]);
    assert_eq!(subtitles::parse("WEBVTT\n\n00:01.000 --> 00:02.500 align:start\nHi"), [Cue::new(1.0, 2.5, "Hi")]);
    let cues = [Cue::new(0.5, 2.0, "One"), Cue::new(61.25, 3725.5, "Two")];
    assert_eq!(subtitles::parse(&subtitles::srt(&cues)), cues);
    let words: Vec<_> = (0..10).map(|i| (i as f64 * 0.3, 0.25, format!("w{i}"))).collect();
    assert_eq!(subtitles::cues(&words).len(), 2);
}

#[test]
fn older_encodings_are_read() {
    let dir = Scratch::new();
    let file = |text: &str| format!("1\n00:00:01,000 --> 00:00:02,000\n{text}\n");
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("utf8", file("Où ça ?").into_bytes(), "Où ça ?"),
        ("utf16", utf16(&file("안녕하세요")), "안녕하세요"),
        ("utf16bom", [vec![0xFF, 0xFE], utf16(&file("Où ça ?"))].concat(), "Où ça ?"),
        ("latin", encoding_rs::WINDOWS_1252.encode(&file("Où ça ? C’est là, déjà")).0.into_owned(), "Où ça ? C’est là, déjà"),
        ("korean", encoding_rs::EUC_KR.encode(&file("안녕하세요, 반갑습니다")).0.into_owned(), "안녕하세요, 반갑습니다"),
    ];
    for (name, bytes, want) in cases {
        let path = dir.join(&format!("{name}.srt"));
        std::fs::write(&path, bytes).unwrap();
        let got: Vec<String> = subtitles::read(&path).unwrap().into_iter().map(|c| c.text).collect();
        assert_eq!(got, [want], "{name}");
    }
}

fn opts(changes: Value) -> Value {
    let mut all = add_subtitles::ui().default_opts();
    for (k, v) in changes.as_object().unwrap() {
        all[k] = v.clone();
    }
    all
}

/// How many near-white pixels the middle of the bottom fifth has.
fn white_at_bottom(video: &std::path::Path) -> usize {
    let frame = gray(video, 1.0, 320, 240);
    (190..236).flat_map(|y| (40..280).map(move |x| (x, y))).filter(|&(x, y)| frame[y * 320 + x] > 215).count()
}

#[test]
fn add_subtitles_from_a_file() {
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    // A folder name with everything an FFmpeg filter or pattern might trip on.
    let odd = dir.join("it's 50% [a], b; c");
    std::fs::create_dir_all(&odd).unwrap();
    let video = odd.join("clip é.mp4");
    make(&["-f", "lavfi", "-i", "color=c=0x202020:size=640x480:rate=24:duration=3", "-f", "lavfi", "-i", "sine=duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &video);
    let srt = dir.join("words.srt");
    std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:03,000\nHELLO {SUBTITLES} \\N <3\n").unwrap();
    let ctx = Ctx::silent();

    // Default style (burned in), and the large size.
    let burned = add_subtitles::each(&ctx, &video, &opts(json!({ "source": "file", "subtitle_file": srt.to_string_lossy() }))).unwrap();
    assert_eq!(burned.file_name().unwrap().to_string_lossy(), "clip é subtitled.mp4");
    assert_eq!(probe(&burned, "stream=codec_type"), "video\naudio");
    let medium = white_at_bottom(&burned);
    eprintln!("encoder: {}", probe(&burned, "stream_tags=encoder"));
    assert!(medium > 100, "no white text in the picture ({medium} pixels)");
    assert!(white_at_bottom(&video) == 0);
    let large = add_subtitles::each(&ctx, &video, &opts(json!({ "source": "file", "size": "large", "subtitle_file": srt.to_string_lossy() }))).unwrap();
    assert_eq!(large.file_name().unwrap().to_string_lossy(), "clip é subtitled 2.mp4");
    assert!(white_at_bottom(&large) > medium);
    if let Some(keep) = std::env::var_os("TOOLSHED_KEEP") {
        make(&["-ss", "1", "-i", &burned.to_string_lossy(), "-frames:v", "1"], &std::path::Path::new(&keep).join("burned.png"));
    }

    // A file with the video's name, beside it, wins; .srt output.
    std::fs::write(video.with_extension("srt"), "1\n00:00:01,000 --> 00:00:02,000\nsibling\n").unwrap();
    let only = add_subtitles::each(&ctx, &video, &opts(json!({ "source": "file", "style": "srt" }))).unwrap();
    assert_eq!(only.file_name().unwrap().to_string_lossy(), "clip é 2.srt");
    assert_eq!(std::fs::read_to_string(only).unwrap(), "1\n00:00:01,000 --> 00:00:02,000\nsibling\n");

    let soft = add_subtitles::each(&ctx, &video, &opts(json!({ "source": "file", "style": "soft" }))).unwrap();
    assert_eq!(probe(&soft, "stream=codec_name"), "h264\naac\nmov_text");
}

#[test]
fn switchable_subtitles_keep_punctuation() {
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let webm = dir.join("av.webm");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libvpx", "-c:a", "libopus"], &webm);
    let mp4 = dir.join("clip.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &mp4);
    let literal = [Cue::new(0.0, 1.0, "{hm} R&D <3 <i> &lt;\n2nd")];
    for (input, name) in [(&webm, "literal.webm"), (&mp4, "literal.mp4")] {
        let out = dir.join(name);
        subtitles::embed(&Ctx::silent(), &literal, input, &out).unwrap();
        let track = subtitle_track(&out).replace('\u{2060}', "");
        let want = if name.ends_with("webm") { "{hm} R&amp;D &lt;3 &lt;i&gt; &amp;lt;\n2nd".to_string() } else { literal[0].text.clone() };
        assert!(track.contains(&want), "{name}: {track:?}");
    }
    // The page keeps WebM as WebM.
    std::fs::write(webm.with_extension("srt"), "1\n00:00:00,000 --> 00:00:01,000\nHi\n").unwrap();
    let out = add_subtitles::each(&Ctx::silent(), &webm, &opts(json!({ "source": "file", "style": "soft" }))).unwrap();
    assert_eq!(out.extension().unwrap(), "webm");
}

#[test]
fn add_subtitles_says_what_is_wrong() {
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let video = dir.join("v.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=321x241:rate=10:duration=1", "-c:v", "mpeg4"], &video);
    let ctx = Ctx::silent();
    let message = |o: Value| add_subtitles::each(&ctx, &video, &o).unwrap_err().message;
    assert_eq!(message(opts(json!({ "source": "file" }))), "Choose a subtitle file first.");
    let empty = dir.join("empty.srt");
    std::fs::write(&empty, "nothing here").unwrap();
    assert_eq!(message(opts(json!({ "source": "file", "subtitle_file": empty.to_string_lossy() }))), "No subtitles found in that file.");
    assert_eq!(message(opts(json!({ "engine": "windows" }))), "No audio track found.");
    // An odd-sized video still burns (H.264 needs even sizes).
    std::fs::write(video.with_extension("srt"), "1\n00:00:00,000 --> 00:00:01,000\nHi\n").unwrap();
    add_subtitles::each(&ctx, &video, &opts(json!({ "source": "file" }))).unwrap();
    // Cancelled: nothing is left behind.
    let cancelled = Ctx::new(|_| {}, |_, _| {}, std::sync::Arc::new(true.into()), Vec::new());
    assert!(add_subtitles::each(&cancelled, &video, &opts(json!({ "source": "file" }))).unwrap_err().cancelled);
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("subtitled 2")).collect();
    assert!(left.is_empty());
}
