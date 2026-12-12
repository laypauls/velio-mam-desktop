// Categories: Happy (T-ipc-subdel-01 계약 모양·삭제·멱등) / Business rule (02 진행 중이면 ai_busy, 변경 없음) / Validation (03 없는 자산 not_found)
use mam_core::ai_store::{TranscriptRecord, TranscriptSegment, save_transcript};

use super::super::AiFailure;
use super::super::test_support::Fx;
use super::*;
use crate::error::{CommandError, ErrorCode};

fn seed_transcript(fx: &Fx, id: i64) {
    fx.insert_asset(id, "video", "a.mp4");
    fx.pool
        .write(Priority::High, move |c| {
            let rec = TranscriptRecord {
                language: "ja".into(),
                segments: vec![TranscriptSegment {
                    start_ms: 0,
                    end_ms: 1000,
                    text: "こんにちは".into(),
                }],
                engine: "whisper.cpp".into(),
                model: "ggml-base".into(),
            };
            save_transcript(c, &mam_db::SystemClock, id, &rec).unwrap();
            Ok(())
        })
        .unwrap();
}

fn transcript_rows(fx: &Fx) -> i64 {
    fx.pool
        .read(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM transcripts", [], |r| r.get(0))
                    .unwrap(),
            )
        })
        .unwrap()
}

#[test]
fn t_ipc_subdel_01_deletes_transcript_and_serializes_to_the_contract() {
    // Arrange
    let fx = Fx::new();
    seed_transcript(&fx, 1);
    assert!(fx.service.get_asset_ai(1).unwrap().transcript.is_some());

    // Act
    let first = fx.service.delete_subtitle(1).unwrap();
    let again = fx.service.delete_subtitle(1).unwrap();

    // Assert: `{ "deleted": boolean }` 만, 두 번째 호출은 멱등(false)
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::json!({"deleted": true})
    );
    assert_eq!(
        serde_json::to_value(again).unwrap(),
        serde_json::json!({"deleted": false})
    );
    assert!(fx.service.get_asset_ai(1).unwrap().transcript.is_none());
    assert_eq!(transcript_rows(&fx), 0);
}

#[test]
fn t_ipc_subdel_02_queued_or_running_stt_maps_to_ai_busy_and_changes_nothing() {
    for state in ["queued", "running"] {
        // Arrange
        let fx = Fx::new();
        seed_transcript(&fx, 1);
        fx.pool
            .write(Priority::High, move |c| {
                c.execute(
                    "INSERT INTO ai_task_state (asset_id, kind, state, attempts, updated_at)
                     VALUES (1, 'stt', ?1, 0, 0)",
                    [state],
                )?;
                Ok(())
            })
            .unwrap();

        // Act
        let e = fx.service.delete_subtitle(1).unwrap_err();

        // Assert
        assert!(matches!(e, AiFailure::Busy), "{state}");
        let ce: CommandError = e.into();
        assert_eq!(ce.code(), ErrorCode::AiBusy);
        assert_eq!(serde_json::to_value(ce.code()).unwrap(), "ai_busy");
        assert_eq!(transcript_rows(&fx), 1, "{state}");
    }
}

#[test]
fn t_ipc_subdel_03_missing_asset_maps_to_not_found() {
    let fx = Fx::new();

    let e = fx.service.delete_subtitle(404).unwrap_err();

    assert!(matches!(e, AiFailure::NotFound));
    let ce: CommandError = e.into();
    assert_eq!(ce.code(), ErrorCode::NotFound);
    assert_eq!(serde_json::to_value(ce.code()).unwrap(), "not_found");
}
