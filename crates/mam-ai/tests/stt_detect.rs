//! T-stt-detect-06~09 - 언어 사전 감지가 들어간 엔진 흐름. 분류: Happy / Boundary / External / Concurrency(취소).
//! ffmpeg·whisper 는 `CommandRunner` 스텁이다. 원본 입력 파일은 읽기 전용으로만 쓰이고 시험 끝에 불변을 단언한다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_ai::AiError;
use mam_ai::local::stt::{
    CommandOutput, CommandRunner, Language, RunOptions, SttConfig, SttEngine, SttPaths, Tool,
};

const JSON: &str = r#"{"result":{"language":"ja"},"transcription":[{"offsets":{"from":0,"to":1000},"text":" こんにちは"}]}"#;

type Whisper = dyn Fn(&[OsString], usize) -> Result<CommandOutput, AiError> + Send + Sync;

/// `wav_secs` 길이의 WAV 를 만들고, 감지 호출(`-dl`)은 `detect(args, 감지 호출 순번)` 에 맡긴다.
struct Fake {
    wav_secs: u64,
    rate: u32,
    chans: u16,
    list: bool,
    /// 감지 호출 시점에 읽어 둔 조각 파일 (경로, 바이트) - 호출이 끝나면 지워지므로 그때 복사한다
    slices: Mutex<Vec<(PathBuf, Vec<u8>)>>,
    detect: Box<Whisper>,
    calls: Mutex<Vec<(Tool, Vec<OsString>, Duration)>>,
}

impl CommandRunner for Fake {
    fn run(
        &self,
        tool: Tool,
        _p: &Path,
        args: &[OsString],
        o: &RunOptions,
    ) -> Result<CommandOutput, AiError> {
        self.calls
            .lock()
            .unwrap()
            .push((tool, args.to_vec(), o.timeout));
        match tool {
            Tool::Ffmpeg => {
                let w = wav(self.rate, self.chans, self.list, &pcm(self.wav_secs));
                std::fs::write(args.last().unwrap(), w).unwrap();
            }
            Tool::WhisperCli if args.iter().any(|a| a == "-dl") => {
                let slice = PathBuf::from(&args[args.iter().position(|a| a == "-f").unwrap() + 1]);
                let bytes = std::fs::read(&slice).expect("slice must exist during the run");
                self.slices.lock().unwrap().push((slice, bytes));
                let n = self
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, a, _)| a.iter().any(|x| x == "-dl"))
                    .count()
                    - 1;
                return (self.detect)(args, n);
            }
            Tool::WhisperCli => {
                let i = args.iter().position(|a| a == "-of").unwrap();
                std::fs::write(
                    format!("{}.json", PathBuf::from(&args[i + 1]).display()),
                    JSON,
                )
                .unwrap();
            }
        }
        Ok(out(0, ""))
    }
}

fn out(code: i32, stderr: &str) -> CommandOutput {
    CommandOutput {
        code: Some(code),
        stdout: String::new(),
        stderr: stderr.into(),
    }
}

fn line(lang: &str, p: &str) -> String {
    format!("whisper_init...\nwhisper_full_with_state: auto-detected language: {lang} (p = {p})\n")
}

/// 위치마다 값이 다른 PCM (바이트 i = i % 251) - 조각이 어느 구간인지 바이트로 구별된다.
fn pcm(secs: u64) -> Vec<u8> {
    (0..32_000 * secs as usize)
        .map(|i| (i % 251) as u8)
        .collect()
}

/// RIFF/fmt/(LIST)/data 구조의 WAV.
fn wav(rate: u32, chans: u16, list: bool, pcm: &[u8]) -> Vec<u8> {
    let mut v = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&chans.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2 * u32::from(chans)).to_le_bytes());
    v.extend_from_slice(&(2 * chans).to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    if list {
        v.extend_from_slice(b"LIST");
        v.extend_from_slice(&5u32.to_le_bytes());
        v.extend_from_slice(b"INFOx\0"); // 홀수 크기 + 패딩
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    v.extend_from_slice(pcm);
    v
}

fn fake(wav_secs: u64, detect: Box<Whisper>) -> Arc<Fake> {
    fake_with(wav_secs, 16_000, 1, false, detect)
}

fn fake_with(wav_secs: u64, rate: u32, chans: u16, list: bool, detect: Box<Whisper>) -> Arc<Fake> {
    Arc::new(Fake {
        wav_secs,
        rate,
        chans,
        list,
        slices: Mutex::new(Vec::new()),
        detect,
        calls: Mutex::new(Vec::new()),
    })
}

fn run(f: &Arc<Fake>, cfg: SttConfig) -> Result<mam_ai::local::stt::Transcript, AiError> {
    let media = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let input = media.path().join("a.mp4");
    std::fs::write(&input, b"orig").unwrap();
    let mtime = std::fs::metadata(&input).unwrap().modified().unwrap();
    let r = SttEngine::new(
        f.clone(),
        SttPaths {
            whisper_cli: "whisper-cli.exe".into(),
            ffmpeg: "ffmpeg.exe".into(),
            model: "model.bin".into(),
        },
        cfg,
    )
    .transcribe(&input, work.path(), None);
    // 원본 보호 + 임시 폴더 정리
    assert_eq!(std::fs::read(&input).unwrap(), b"orig");
    assert_eq!(
        std::fs::metadata(&input).unwrap().modified().unwrap(),
        mtime
    );
    assert_eq!(std::fs::read_dir(work.path()).unwrap().count(), 0);
    r
}

fn flag(args: &[OsString], f: &str) -> String {
    let i = args
        .iter()
        .position(|a| a == f)
        .unwrap_or_else(|| panic!("no {f}"));
    args[i + 1].to_string_lossy().into_owned()
}

fn main_call(f: &Fake) -> Vec<OsString> {
    let calls = f.calls.lock().unwrap();
    let mains: Vec<_> = calls
        .iter()
        .filter(|(t, a, _)| *t == Tool::WhisperCli && !a.iter().any(|x| x == "-dl"))
        .collect();
    assert_eq!(mains.len(), 1, "exactly one main transcription");
    mains[0].1.clone()
}

fn detect_calls(f: &Fake) -> Vec<Vec<OsString>> {
    f.calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, a, _)| a.iter().any(|x| x == "-dl"))
        .map(|(_, a, _)| a.clone())
        .collect()
}

#[test]
fn t_stt_detect_06_long_file_votes_and_main_run_uses_majority_language() {
    // Arrange: 도입부 en(0.57) 오판, 이후 구간은 ja
    let f = fake(
        1000,
        Box::new(|_, n| {
            Ok(out(
                0,
                &line(
                    ["en", "ja", "ja"][n],
                    ["0.571140", "0.991373", "0.977418"][n],
                ),
            ))
        }),
    );

    // Act
    run(&f, SttConfig::default()).unwrap();

    // Assert: -ot/-d 없음(whisper 는 감지 때 무시한다), -np 없음, 표본마다 다른 조각 파일, 본 전사는 -l ja
    let det = detect_calls(&f);
    assert_eq!(det.len(), 3);
    let mut paths: Vec<String> = det.iter().map(|a| flag(a, "-f")).collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 3, "each sample has its own slice file");
    for a in &det {
        assert_eq!(flag(a, "-l"), "auto");
        for banned in ["-ot", "-d", "-np"] {
            assert!(
                !a.iter().any(|x| x == banned),
                "{banned} must not be passed"
            );
        }
    }
    // 조각 = 원본 PCM 의 10/30/50 % 위치에서 30 s (바이트 단위로 일치), 안전한 위치(작업 폴더)에 쓰였다
    let src = pcm(1000);
    let slices = f.slices.lock().unwrap();
    for (i, start_s) in [100usize, 300, 500].into_iter().enumerate() {
        let (path, bytes) = &slices[i];
        assert_eq!(
            &bytes[44..],
            &src[start_s * 32_000..(start_s + 30) * 32_000]
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("detect-")
        );
    }
    drop(slices);
    let calls = f.calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .filter(|c| c.1.iter().any(|x| x == "-dl"))
            .all(|c| c.2 == Duration::from_secs(60))
    );
    drop(calls);
    assert_eq!(flag(&main_call(&f), "-l"), "ja");
}

#[test]
fn t_stt_detect_07_all_detection_runs_failing_falls_back_to_auto() {
    // Arrange: 비정상 종료, 시간 초과, 줄 없음
    let f = fake(
        1000,
        Box::new(|_, n| match n {
            0 => Ok(out(3, "boom")),
            1 => Err(AiError::Timeout {
                tool: "whisper-cli",
                timeout: Duration::from_secs(60),
            }),
            _ => Ok(out(0, "no detection line here")),
        }),
    );

    // Act: 감지 실패는 전사 실패가 아니다
    let t = run(&f, SttConfig::default()).unwrap();

    // Assert
    assert_eq!(t.segments.len(), 1);
    assert_eq!(detect_calls(&f).len(), 3);
    assert_eq!(flag(&main_call(&f), "-l"), "auto");
}

#[test]
fn t_stt_detect_08_cancel_during_detection_skips_main_transcription() {
    // Arrange: 두 번째 감지에서 취소
    let f = fake(
        1000,
        Box::new(|_, n| {
            if n == 0 {
                Ok(out(0, &line("ja", "0.9")))
            } else {
                Err(AiError::Cancelled {
                    tool: "whisper-cli",
                })
            }
        }),
    );

    // Act
    let err = run(&f, SttConfig::default()).unwrap_err();

    // Assert: 세 번째 감지도 본 전사도 실행되지 않았다
    assert!(matches!(err, AiError::Cancelled { .. }), "{err}");
    assert_eq!(detect_calls(&f).len(), 2);
    let calls = f.calls.lock().unwrap();
    assert!(
        !calls
            .iter()
            .any(|(t, a, _)| *t == Tool::WhisperCli && !a.iter().any(|x| x == "-dl")),
        "no main run after cancel"
    );
}

#[test]
fn t_stt_detect_09_short_file_and_fixed_language_skip_detection() {
    // 90 s 이하(경계 포함)는 감지 없이 auto
    for secs in [10, 90] {
        let f = fake(secs, Box::new(|_, _| panic!("must not detect")));
        run(&f, SttConfig::default()).unwrap();
        assert!(detect_calls(&f).is_empty(), "{secs}s");
        assert_eq!(flag(&main_call(&f), "-l"), "auto");
    }
    // 90 s 초과 경계는 감지한다
    let f = fake(91, Box::new(|_, _| Ok(out(0, &line("ko", "0.9")))));
    run(&f, SttConfig::default()).unwrap();
    assert_eq!(detect_calls(&f).len(), 3);
    assert_eq!(flag(&main_call(&f), "-l"), "ko");

    // 언어 고정이면 긴 파일도 감지하지 않는다
    let f = fake(1000, Box::new(|_, _| panic!("must not detect")));
    let cfg = SttConfig {
        language: Language::Fixed("en".into()),
        ..Default::default()
    };
    run(&f, cfg).unwrap();
    assert_eq!(flag(&main_call(&f), "-l"), "en");
}

#[test]
fn t_stt_detect_10_low_confidence_everywhere_still_picks_best_single() {
    let f = fake(
        1000,
        Box::new(|_, n| {
            Ok(out(
                0,
                &line(["en", "ja", "ko"][n], ["0.30", "0.45", "0.20"][n]),
            ))
        }),
    );
    run(&f, SttConfig::default()).unwrap();
    assert_eq!(flag(&main_call(&f), "-l"), "ja");
}

#[test]
fn t_stt_detect_17_slice_bytes_match_source_range_even_with_list_chunk() {
    // Arrange: LIST 청크(홀수 크기)가 data 앞에 있는 WAV
    for list in [false, true] {
        let f = fake_with(
            100,
            16_000,
            1,
            list,
            Box::new(|_, _| Ok(out(0, &line("ko", "0.9")))),
        );

        // Act
        run(&f, SttConfig::default()).unwrap();

        // Assert: 100 s -> 시작 10/30/50 s, 길이 30 s (50 s 구간은 끝까지 50 s 이상이라 30 s)
        let src = pcm(100);
        let slices = f.slices.lock().unwrap();
        assert_eq!(slices.len(), 3, "list={list}");
        for (i, start_s) in [10usize, 30, 50].into_iter().enumerate() {
            assert_eq!(slices[i].1.len(), 44 + 30 * 32_000, "list={list}");
            assert_eq!(
                &slices[i].1[44..],
                &src[start_s * 32_000..(start_s + 30) * 32_000],
                "list={list} start={start_s}"
            );
        }
        drop(slices);
        assert_eq!(flag(&main_call(&f), "-l"), "ko");
    }
}

#[test]
fn t_stt_detect_18_non_16k_or_stereo_wav_skips_detection_and_uses_auto() {
    for (rate, chans) in [(44_100u32, 1u16), (16_000, 2)] {
        let f = fake_with(
            100,
            rate,
            chans,
            false,
            Box::new(|_, _| panic!("must not detect")),
        );

        let t = run(&f, SttConfig::default()).unwrap();

        assert_eq!(t.segments.len(), 1);
        assert!(detect_calls(&f).is_empty(), "{rate}/{chans}");
        assert_eq!(flag(&main_call(&f), "-l"), "auto");
    }
}

#[test]
fn t_stt_detect_19_slices_are_removed_after_each_run_on_success_failure_and_cancel() {
    // run() 이 끝날 때 작업 폴더가 비어 있음을 단언한다. 여기서는 감지 호출 도중에도 이전 조각이 남지 않음을 본다.
    let seen = Arc::new(Mutex::new(Vec::<usize>::new()));
    let seen2 = seen.clone();
    let f = fake(
        1000,
        Box::new(move |args, n| {
            let slice = PathBuf::from(&args[args.iter().position(|a| a == "-f").unwrap() + 1]);
            let left = std::fs::read_dir(slice.parent().unwrap())
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("detect-")
                })
                .count();
            seen2.lock().unwrap().push(left);
            match n {
                0 => Ok(out(0, &line("ja", "0.9"))),
                1 => Ok(out(3, "boom")),
                _ => Err(AiError::Cancelled {
                    tool: "whisper-cli",
                }),
            }
        }),
    );

    let err = run(&f, SttConfig::default()).unwrap_err();

    assert!(matches!(err, AiError::Cancelled { .. }), "{err}");
    // 호출마다 자기 조각 하나뿐 (성공·실패 뒤 지워졌다), 취소 뒤에도 폴더가 비어 있다(run 내부 단언)
    assert_eq!(*seen.lock().unwrap(), vec![1, 1, 1]);
}
