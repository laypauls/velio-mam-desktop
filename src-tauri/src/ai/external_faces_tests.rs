// Categories: 보안 회귀 (인물 이름·얼굴 정보는 외부 AI 요청 본문에 실리지 않는다) / Business rule (동의 후 정상 전송은 그대로)
use std::sync::Arc;

use super::super::test_support::Fx;
use super::*;

fn adapter(fx: &Fx) -> ExternalAdapter {
    ExternalAdapter::new(
        Arc::clone(&fx.service.store),
        Arc::clone(&fx.service.vault),
        fx.transport.clone(),
        Arc::clone(&fx.pool),
        fx.dir.path().join("tmp"),
        Arc::clone(&fx.service.cli),
    )
}

fn seed_faces(fx: &Fx) {
    fx.pool
        .write(mam_db::Priority::Low, |c| {
            c.execute(
                "INSERT INTO persons (name, face_count, asset_count, created_at, updated_at) VALUES ('SECRET-홍길동-NAME', 1, 1, 1, 1)",
                [],
            )
            .map_err(mam_db::DbError::from)?;
            c.execute(
                "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                    dimension, raw_offset, person_id, created_at)
                 VALUES (1, 0.1, 0.1, 0.5, 0.5, 1, 1, 'sface-test', '1', 8, 0, 1, 1)",
                [],
            )
            .map_err(mam_db::DbError::from)?;
            Ok(())
        })
        .unwrap();
}

/// 같은 자산·같은 요청을 보내고 외부로 나간 본문을 돌려준다
fn sent_body(with_faces: bool) -> Vec<u8> {
    let fx = Fx::new();
    fx.insert_asset(1, "image", "photos/a.jpg");
    if with_faces {
        seed_faces(&fx);
    }
    fx.consent_and_key();
    let thumb = fx.write_thumb("t1.jpg");
    let req = ExternalRequest {
        asset_id: 1,
        media_type: "image".into(),
        kinds: vec![StepKind::Describe],
        language: "ko".into(),
        transfer: mam_core::ai_jobs::Transfer {
            include_metadata: true,
            ..Default::default()
        },
        images: vec![mam_core::ai_jobs::ImageInput {
            path: thumb,
            frame: None,
        }],
    };
    adapter(&fx).analyze(&req).unwrap();
    assert_eq!(fx.transport.count(), 1);
    fx.transport.seen.lock().unwrap()[0].1.clone()
}

#[test]
fn t_face_88_external_request_body_never_contains_person_names_or_face_data() {
    // Arrange / Act: 이름 있는 인물·얼굴이 있는 자산과 없는 자산이 같은 요청을 보낸다
    let with = sent_body(true);
    let without = sent_body(false);

    // Assert: 요청은 나갔고(동의 경로 정상), 이름이 실리지 않았으며, 인물 데이터 유무가 본문을 바꾸지 않는다
    let text = String::from_utf8_lossy(&with).to_string();
    assert!(!text.contains("SECRET") && !text.contains("홍길동"));
    assert_eq!(
        with, without,
        "인물 데이터가 외부 요청 본문에 영향을 주면 안 된다"
    );
}
