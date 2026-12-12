//! 사전 언어 감지 실행 - 표본 구간을 작업 임시 폴더에 별도 WAV 로 잘라 whisper-cli 에 넘긴다.
//!
//! whisper.cpp 는 감지 때 `-ot`/`-d` 를 무시하고 항상 파일 맨 앞 30초만 본다(실측). 그래서 구간을 잘라 넘긴다.
//! 조각 파일은 `audio.wav` 와 같은 작업 폴더에만 쓰고, 감지 실행 직후(오류·취소 포함) 지운다.

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use super::detect::{self, parse_detected_language, vote};
use super::wav::{locate_pcm, write_slice};
use super::{CancelToken, SttEngine, Tool};
use crate::error::{AiError, Result};

/// 드롭 시 조각 파일을 지운다.
struct SliceFile(PathBuf);

impl Drop for SliceFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl SttEngine {
    /// 사전 언어 감지 - 확정할 언어 코드, 결정 못 하면 `None`(= `auto`). 감지 실패는 전사 실패가 아니다.
    /// 취소(`Cancelled`)만 오류로 전파한다. WAV 가 16 kHz mono s16le 가 아니면 감지하지 않는다.
    pub(super) fn detect_language(
        &self,
        wav: &Path,
        seconds: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<Option<String>> {
        let offsets = detect::sample_offsets_ms(seconds);
        if offsets.is_empty() {
            return Ok(None);
        }
        let pcm = File::open(wav)
            .and_then(|mut f| {
                let len = f.metadata()?.len();
                Ok(locate_pcm(&mut f, len))
            })
            .ok()
            .flatten();
        let Some(pcm) = pcm else {
            tracing::warn!("stt language detection skipped: unsupported wav layout");
            return Ok(None);
        };
        let mut samples = Vec::new();
        for (i, offset) in offsets.into_iter().enumerate() {
            let slice = SliceFile(wav.with_file_name(format!("detect-{i}.wav")));
            if write_slice(wav, pcm, offset, detect::WINDOW_MS, &slice.0).is_err() {
                tracing::warn!(offset_ms = offset, "stt language sample slice failed");
                continue;
            }
            let args: Vec<OsString> = vec![
                "-m".into(),
                self.paths.model.as_os_str().to_owned(),
                "-f".into(),
                slice.0.as_os_str().to_owned(),
                "-l".into(),
                "auto".into(),
                "-dl".into(),
                "-t".into(),
                self.cfg.threads.max(1).to_string().into(),
            ];
            let run = self.run_capture(
                Tool::WhisperCli,
                &self.paths.whisper_cli,
                &args,
                self.cfg.detect_timeout,
                cancel,
            );
            drop(slice);
            match run {
                Ok(out) => match parse_detected_language(&out.stderr) {
                    Some(d) => {
                        tracing::info!(offset_ms = offset, lang = %d.lang, p = d.prob, "stt language sample");
                        samples.push(d);
                    }
                    None => tracing::warn!(offset_ms = offset, "stt language sample unparseable"),
                },
                Err(e @ AiError::Cancelled { .. }) => return Err(e),
                // 오류 문구에는 경로·stderr 가 섞일 수 있어 종류만 남긴다
                Err(e) => {
                    let kind = match e {
                        AiError::Timeout { .. } => "timeout",
                        AiError::ToolFailed { .. } => "tool_failed",
                        _ => "other",
                    };
                    tracing::warn!(offset_ms = offset, kind, "stt language sample failed");
                }
            }
        }
        let decided = vote(&samples);
        tracing::info!(
            lang = decided.as_deref().unwrap_or("auto"),
            samples = samples.len(),
            "stt language decided"
        );
        Ok(decided)
    }
}
