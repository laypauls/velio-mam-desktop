// Categories: Business rule (모델 준비 전 대기·켜짐 틱) / External (실제 모델 — 환경 변수 없으면 SKIP) / 원본 보호 (읽기 전용)
use std::sync::Arc;

use mam_ai::models::{Manifest, ids};
use mam_media::MediaTools;

use super::LocalFaceAnalyzer;
use super::tests::env;

/// 실제 모델 시험 — `MAM_AI_TEST_FACE_MODELS` (`yunet_2026may.onnx`, `sface_2021dec.onnx` 가 있는 폴더)가 없으면 건너뛴다.
fn real_analyzer(test: &str) -> Option<(tempfile::TempDir, Arc<LocalFaceAnalyzer>)> {
    let Some(dir) = std::env::var_os("MAM_AI_TEST_FACE_MODELS")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
    else {
        println!("SKIP {test}: MAM_AI_TEST_FACE_MODELS not set");
        return None;
    };
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(mam_ai::models::ModelStore::new(
        tmp.path().join("models"),
        Manifest::builtin().unwrap(),
    ));
    let tools = Arc::new(MediaTools::with_paths(
        None,
        None,
        Arc::new(mam_media::ProcessRunner),
    ));
    let analyzer = LocalFaceAnalyzer::new(tools, Arc::clone(&store));
    assert!(
        !mam_core::faces::FaceAnalyzer::ready(&*analyzer),
        "받기 전에는 준비 안 됨"
    );
    for (id, file) in [
        (ids::FACE_DETECT, "yunet_2026may.onnx"),
        (ids::FACE_EMBED, "sface_2021dec.onnx"),
    ] {
        let to = tmp.path().join("models").join(id).join("model.onnx");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(dir.join(file), to).unwrap();
    }
    Some((tmp, analyzer))
}

#[test]
fn t_face_97_real_models_find_no_faces_in_blank_images_fail_cleanly_on_bad_files_and_never_touch_the_original()
 {
    use mam_core::faces::{FaceAnalyzer, FaceMedia, FaceRequest, FailureKind};
    let Some((tmp, analyzer)) = real_analyzer("t_face_97") else {
        return;
    };
    // Arrange: 빈 PNG 와 손상 파일
    let blank = tmp.path().join("blank.png");
    image::RgbImage::from_pixel(1600, 900, image::Rgb([120, 120, 120]))
        .save(&blank)
        .unwrap();
    let bad = tmp.path().join("bad.jpg");
    std::fs::write(&bad, b"not an image").unwrap();
    let before = (
        std::fs::read(&blank).unwrap(),
        std::fs::metadata(&blank).unwrap().modified().unwrap(),
    );
    let req = |path: &std::path::Path| FaceRequest {
        asset_id: 1,
        media: FaceMedia::Image,
        path: path.to_path_buf(),
    };

    // Act
    assert!(analyzer.ready());
    let none = analyzer.analyze(&req(&blank), &|| false).unwrap();
    analyzer.unload(); // 내려놓았다가 다시 읽어도 동작한다
    let again = analyzer.analyze(&req(&blank), &|| false).unwrap();
    let err = analyzer.analyze(&req(&bad), &|| false).unwrap_err();

    // Assert
    assert!(none.is_empty() && again.is_empty());
    assert_eq!(
        (err.kind, err.code),
        (FailureKind::Permanent, "decode_failed")
    );
    assert_eq!(
        (
            std::fs::read(&blank).unwrap(),
            std::fs::metadata(&blank).unwrap().modified().unwrap()
        ),
        before,
        "원본 무변경"
    );
}

#[test]
fn t_face_98_real_models_detect_a_portrait_and_return_unit_vectors_and_decodable_crops() {
    use mam_core::faces::{FaceAnalyzer, FaceMedia, FaceRequest};
    // 얼굴 사진은 저장소에 없다 — `MAM_AI_TEST_FACE_IMAGE` (얼굴이 있는 JPEG/PNG 한 장)가 있을 때만 실행한다
    let Some(image_path) = std::env::var_os("MAM_AI_TEST_FACE_IMAGE")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        println!("SKIP t_face_98: MAM_AI_TEST_FACE_IMAGE not set");
        return;
    };
    let Some((tmp, analyzer)) = real_analyzer("t_face_98") else {
        return;
    };
    let copy = tmp.path().join("p.jpg");
    std::fs::copy(&image_path, &copy).unwrap();
    let req = FaceRequest {
        asset_id: 1,
        media: FaceMedia::Image,
        path: copy,
    };

    // Act
    let a = analyzer.analyze(&req, &|| false).unwrap();
    let b = analyzer.analyze(&req, &|| false).unwrap();

    // Assert
    assert!(!a.is_empty(), "얼굴을 찾아야 한다");
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.embedding.len(), 128);
        let norm: f32 = x.embedding.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-3, "{norm}");
        let same: f32 = x
            .embedding
            .iter()
            .zip(&y.embedding)
            .map(|(p, q)| p * q)
            .sum();
        assert!(same > 0.9999, "같은 입력은 같은 벡터 {same}");
        assert!(
            x.bbox.iter().all(|v| (0.0..=1.0).contains(v)) && x.bbox[2] > 0.0 && x.bbox[3] > 0.0
        );
        assert!(x.det_score >= 0.7 && (0.0..=1.0).contains(&x.quality));
        let crop =
            image::load_from_memory_with_format(&x.crop_webp, image::ImageFormat::WebP).unwrap();
        assert_eq!((crop.width(), crop.height()), (128, 128));
        assert_eq!(x.frame_ms, None);
    }
}

#[test]
fn t_face_99_scheduler_tick_does_nothing_when_off_and_waits_for_models_when_on() {
    use super::runner::{TickState, tick};
    // Arrange: 자산이 있는 꺼진 상태
    let e = env();
    e.fx.insert_asset(1, "image", "a.jpg");
    e.fx.insert_asset(2, "video", "b.mp4");
    let mut st = TickState::default();

    // Act / Assert 1: 꺼짐 — 여러 번 돌아도 행·작업·모델 이벤트가 없다
    for _ in 0..13 {
        tick(&e.svc, &mut st).unwrap();
        st.n += 1;
    }
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    assert_eq!(e.count("SELECT COUNT(*) FROM jobs"), 0);
    assert!(e.events("models://progress").is_empty() && e.events("faces://progress").is_empty());

    // Act / Assert 2: 켜졌지만 모델이 없다 — 새 자산은 대기 행만 만들고 작업은 만들지 않는다
    e.svc.set_notice_accepted(true).unwrap();
    e.fx.pool
        .write(mam_db::Priority::High, |c| {
            mam_core::faces::set_enabled(c, true).map_err(mam_db::DbError::from)
        })
        .unwrap();
    tick(&e.svc, &mut st).unwrap();
    assert_eq!(
        e.count("SELECT COUNT(*) FROM face_task_state WHERE state = 'queued'"),
        1
    );
    assert_eq!(e.count("SELECT COUNT(*) FROM jobs"), 0);

    // Act / Assert 3: 모델이 준비되면 작업을 만든다 (우선순위 55)
    e.fake_ready_models();
    tick(&e.svc, &mut st).unwrap();
    assert_eq!(
        e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND priority = 55"),
        1
    );
    assert!(
        !e.events("faces://progress").is_empty(),
        "처리 중에는 진행 이벤트"
    );
}

#[test]
fn t_face_106_progress_events_are_throttled_to_the_minimum_interval() {
    use super::runner::{MIN_PROGRESS_INTERVAL, progress_throttled};
    let now = std::time::Instant::now();
    // 처음에는 보낸다 / 간격 안이면 막고 / 간격이 지나면 다시 보낸다
    assert!(!progress_throttled(None, now));
    assert!(progress_throttled(Some(now), now));
    assert!(progress_throttled(
        Some(now),
        now + MIN_PROGRESS_INTERVAL / 2
    ));
    assert!(!progress_throttled(Some(now), now + MIN_PROGRESS_INTERVAL));
}
