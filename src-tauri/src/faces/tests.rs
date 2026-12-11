// Categories: Business rule (꺼짐 기본·안내 확인·모델·작업 0건) / Validation (오류 코드·이름 비노출) / Boundary (끄기·삭제) / 보안 회귀 (이름이 색인·외부·플러그인으로 나가지 않는다)
use std::sync::Arc;

use mam_ai::models::{Manifest, ids};
use mam_core::SharedClock;
use mam_core::faces::{FaceError, FaceScheduler, GROUP_THRESHOLD_DEFAULT};
use mam_media::MediaTools;

use super::*;
use crate::ai::test_support::Fx;
use crate::error::{CommandError, ErrorCode};

pub(super) struct Env {
    pub(super) fx: Fx,
    pub(super) svc: Arc<FaceService>,
}

pub(super) fn env() -> Env {
    let fx = Fx::new();
    let clock: SharedClock = fx.clock.clone();
    let models = Arc::clone(&fx.service.models);
    let tools = Arc::new(MediaTools::with_paths(
        None,
        None,
        Arc::new(mam_media::ProcessRunner),
    ));
    let svc = FaceService::new(FaceServiceDeps {
        pool: Arc::clone(&fx.pool),
        clock,
        queue: Arc::clone(&fx.queue),
        analyzer: LocalFaceAnalyzer::new(tools, Arc::clone(models.store())),
        models,
        sink: fx.sink.clone(),
        data_root: fx.dir.path().to_path_buf(),
        cache_root: fx.dir.path().join("cache"),
    });
    Env { fx, svc }
}

impl Env {
    /// 두 얼굴 모델을 "준비됨"으로 만든다 — 크기만 맞는 희소 파일 (다운로드·네트워크 없음, 추론은 하지 않는다)
    pub(super) fn fake_ready_models(&self) {
        let m = Manifest::builtin().unwrap();
        for id in [ids::FACE_DETECT, ids::FACE_EMBED] {
            let f = &m.get(id).unwrap().files[0];
            let p = self.fx.dir.path().join("models").join(id).join(&f.path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::File::create(&p).unwrap().set_len(f.size).unwrap();
        }
    }

    pub(super) fn count(&self, sql: &'static str) -> i64 {
        self.fx
            .pool
            .read(|c| Ok::<_, mam_db::DbError>(c.query_row(sql, [], |r| r.get(0))?))
            .unwrap()
    }

    pub(super) fn events(&self, name: &str) -> Vec<serde_json::Value> {
        self.fx
            .sink
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

pub(super) fn args(enabled: bool, delete_data: bool) -> SetEnabledArgs {
    SetEnabledArgs {
        enabled,
        delete_data,
    }
}

#[test]
fn t_face_80_default_status_is_off_with_missing_models_and_camel_case_json() {
    // Arrange / Act
    let e = env();
    let st = e.svc.status().unwrap();
    let json = serde_json::to_value(&st).unwrap();

    // Assert
    assert!(!st.enabled && !st.notice_accepted && !st.paused);
    assert_eq!(st.detector.state, "missing");
    assert_eq!(st.embedder.state, "missing");
    assert_eq!(st.detector.model_id, ids::FACE_DETECT);
    for key in [
        "enabled",
        "noticeAccepted",
        "detector",
        "embedder",
        "counts",
        "paused",
    ] {
        assert!(json.get(key).is_some(), "{key}");
    }
    assert!(json["counts"].get("queued").is_some() && json["detector"].get("sizeBytes").is_some());
    // 설정 > AI 의 로컬 모델 목록에는 얼굴 모델이 섞이지 않는다
    assert!(
        e.fx.service
            .list_models()
            .iter()
            .all(|m| m.model_id != ids::FACE_DETECT && m.model_id != ids::FACE_EMBED)
    );
}

#[test]
fn t_face_81_enabling_without_the_notice_is_rejected_and_starts_nothing() {
    // Arrange
    let e = env();
    e.fx.insert_asset(1, "image", "a.jpg");

    // Act
    let err = e.svc.set_enabled(args(true, false)).unwrap_err();
    e.svc.join_enqueue();

    // Assert: 거부, 설정 불변, 모델 다운로드 시작 안 함, 작업·상태 0
    assert_eq!(err.code(), ErrorCode::InvalidInput);
    let st = e.svc.status().unwrap();
    assert!(!st.enabled);
    assert_eq!(st.detector.state, "missing");
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    assert_eq!(e.count("SELECT COUNT(*) FROM jobs"), 0);
    assert!(
        e.events("models://progress").is_empty(),
        "다운로드를 시작하지 않았다"
    );
}

#[test]
fn t_face_82_enabling_after_the_notice_queues_existing_assets_and_disabling_cancels_them() {
    // Arrange: 모델은 이미 있고 이미지·영상·음성 자산이 있다
    let e = env();
    e.fake_ready_models();
    e.fx.insert_asset(1, "image", "a.jpg");
    e.fx.insert_asset(2, "video", "b.mp4");
    e.fx.insert_asset(3, "audio", "c.wav");
    e.svc.set_notice_accepted(true).unwrap();

    // Act: 켜기
    let st = e.svc.set_enabled(args(true, false)).unwrap();
    e.svc.join_enqueue();

    // Assert: 이미지만 대기, 작업은 스케줄러 틱이 만든다(등록 예산)
    assert!(st.enabled && st.notice_accepted);
    assert_eq!(st.detector.state, "ready");
    assert_eq!(
        e.count("SELECT COUNT(*) FROM face_task_state WHERE state = 'queued'"),
        1
    );
    let sched = FaceScheduler::new(Arc::clone(&e.svc.hub), Arc::clone(&e.fx.queue));
    assert_eq!(sched.dispatch().unwrap(), 1);
    assert_eq!(
        e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND priority = 55"),
        1
    );
    assert!(!e.events("faces://changed").is_empty());

    // Act 2: 끄기 (데이터 유지)
    let off = e.svc.set_enabled(args(false, false)).unwrap();

    // Assert 2: 대기 작업·상태 행 정리, 설정은 꺼짐
    assert!(!off.enabled);
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    assert_eq!(e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai'"), 0);
    assert_eq!(sched.dispatch().unwrap(), 0, "꺼진 뒤에는 등록하지 않는다");
}

#[test]
fn t_face_83_disabling_with_delete_data_wipes_everything_and_reports_the_change() {
    // Arrange
    let e = env();
    e.fake_ready_models();
    e.fx.insert_asset(1, "image", "a.jpg");
    e.svc.set_notice_accepted(true).unwrap();
    e.svc.set_enabled(args(true, false)).unwrap();
    e.svc.join_enqueue();
    e.fx.pool
        .write(mam_db::Priority::Low, |c| {
            c.execute(
                "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                    dimension, raw_offset, created_at) VALUES (1, 0, 0, 1, 1, 1, 1, 'm', '1', 8, 0, 1)",
                [],
            )
            .map_err(mam_db::DbError::from)?;
            Ok(())
        })
        .unwrap();

    // Act
    let st = e.svc.set_enabled(args(false, true)).unwrap();

    // Assert: 꺼짐 + 모든 행 0 + 'delete' 변경 이벤트
    assert!(!st.enabled);
    for t in ["faces", "persons", "face_rejects", "face_task_state"] {
        assert_eq!(
            e.count(match t {
                "faces" => "SELECT COUNT(*) FROM faces",
                "persons" => "SELECT COUNT(*) FROM persons",
                "face_rejects" => "SELECT COUNT(*) FROM face_rejects",
                _ => "SELECT COUNT(*) FROM face_task_state",
            }),
            0,
            "{t}"
        );
    }
    let reasons: Vec<String> = e
        .events("faces://changed")
        .iter()
        .map(|v| v["reason"].as_str().unwrap().to_string())
        .collect();
    assert!(reasons.contains(&"delete".to_string()), "{reasons:?}");
    // 지운 뒤 삭제를 다시 눌러도 안전하다
    assert_eq!(e.svc.delete_all().unwrap().faces, 0);
}

#[test]
fn t_face_84_errors_map_to_fixed_codes_and_never_echo_names_or_paths() {
    // Arrange
    let e = env();
    let secret = "SECRET-이름-9f3a";

    // Act: 없는 인물에 이름 지정 / 형식 오류
    let missing = e.svc.rename(404, Some(secret.into())).unwrap_err();
    let too_long = e.svc.rename(404, Some("가".repeat(500))).unwrap_err();
    let ids_err = e.svc.split(&[]).unwrap_err();
    let internal: CommandError = FaceError::Vector(format!("disk read {secret}")).into();

    // Assert
    assert_eq!(missing.code(), ErrorCode::NotFound);
    assert_eq!(too_long.code(), ErrorCode::InvalidInput);
    assert_eq!(ids_err.code(), ErrorCode::InvalidInput);
    for err in [&missing, &too_long, &ids_err, &internal] {
        let text = serde_json::to_string(err).unwrap();
        assert!(!text.contains(secret) && !text.contains("가가가"), "{text}");
    }
    assert_eq!(internal.code(), ErrorCode::Internal);
}

#[test]
fn t_face_85_person_names_never_reach_the_index_document_or_the_search_text() {
    // Arrange: 인물 하나(이름 있음)와 그 얼굴이 있는 자산
    let e = env();
    e.fx.insert_asset(1, "image", "photos/a.jpg");
    e.fx.pool
        .write(mam_db::Priority::Low, |c| {
            c.execute(
                "INSERT INTO persons (name, face_count, asset_count, created_at, updated_at) VALUES ('SECRET-NAME', 1, 1, 1, 1)",
                [],
            )
            .map_err(mam_db::DbError::from)?;
            c.execute(
                "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                    dimension, raw_offset, person_id, created_at)
                 VALUES (1, 0, 0, 1, 1, 1, 1, 'm', '1', 8, 0, 1, 1)",
                [],
            )
            .map_err(mam_db::DbError::from)?;
            Ok(())
        })
        .unwrap();

    // Act: 색인 문서를 만드는 질의
    let doc =
        e.fx.pool
            .read(|c| Ok::<_, mam_db::DbError>(mam_search::sync::load::load_doc(c, 1).unwrap()))
            .unwrap()
            .expect("indexable asset");

    // Assert: person id 만 있고, 이름이 들어갈 수 있는 모든 텍스트 필드에 없다
    assert_eq!(doc.person_ids, vec![1]);
    let text = [
        doc.file_name.as_str(),
        doc.ai_description.as_str(),
        doc.user_memo.as_str(),
        doc.title.as_str(),
        doc.transcript.as_str(),
    ]
    .join(" ")
        + &doc.user_tags.join(" ")
        + &doc.ai_keywords.join(" ");
    assert!(!text.contains("SECRET"), "{text}");
    assert!(doc.user_fields.is_empty());
}

#[test]
fn t_face_86_sources_that_talk_to_external_ai_or_plugins_never_touch_person_data() {
    // Arrange: 외부 AI 페이로드·어댑터·플러그인 호스트/게이트웨이/런타임 소스 (CRLF 를 정규화한다)
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [
        "../crates/mam-ai/src/external",
        "src/ai",
        "../crates/mam-plugin-host/src",
        "../crates/mam-plugin-gateway/src",
        "../crates/mam-plugin-runtime/src",
    ] {
        collect(&root.join(dir), &mut files);
    }
    let bad = [
        "persons",
        "person_id",
        "person_name",
        "face_task_state",
        "faces::",
        "FROM faces",
        "JOIN faces",
    ];

    // Act
    let mut scanned = 0;
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap().replace("\r\n", "\n");
        // 이 시험 파일과 얼굴 시험 자체는 예외다
        if f.file_name()
            .is_some_and(|n| n.to_string_lossy().contains("faces_tests"))
        {
            continue;
        }
        scanned += 1;
        for b in bad {
            if text.contains(b) {
                hits.push(format!("{} has {b}", f.display()));
            }
        }
    }

    // Assert: 소스를 실제로 읽었고(빈 목록이면 의미 없음) 인물 데이터 참조가 없다
    assert!(scanned > 30, "scanned only {scanned} files");
    assert!(hits.is_empty(), "{hits:?}");
}

fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn t_face_87_group_threshold_is_the_measured_default() {
    // Arrange / Act / Assert: LFW 측정으로 정한 기본값 (정밀도 1.000 · 재현율 0.990)
    assert_eq!(GROUP_THRESHOLD_DEFAULT, 0.55);
}

#[test]
fn t_face_115_persons_get_over_the_cap_is_invalid_input_and_unknown_ids_are_omitted() {
    // Arrange
    let e = env();
    let over: Vec<i64> = (1..=101).collect();

    // Act / Assert
    assert_eq!(
        e.svc.persons_get(&over).unwrap_err().code(),
        ErrorCode::InvalidInput
    );
    assert!(e.svc.persons_get(&[1, 2, 3]).unwrap().is_empty());
    assert!(e.svc.persons_get(&[]).unwrap().is_empty());
}

// Categories: Happy (상태에 반영) / Boundary (0.40·0.70·반올림) / Validation (범위 밖·NaN -> invalid_input, 저장값 불변)
#[test]
fn t_face_132_group_threshold_status_default_set_rounding_and_bounds() {
    // Arrange
    let e = env();
    let json = |e: &Env| serde_json::to_value(e.svc.status().unwrap()).unwrap();

    // Act / Assert: 기본값
    assert_eq!(json(&e)["groupThreshold"], 0.55);
    // 설정 -> 상태에 반영 (반올림 포함, 설정 command 의 반환도 같은 필드)
    assert_eq!(
        e.svc.set_group_threshold(0.553).unwrap().group_threshold,
        0.55
    );
    assert_eq!(
        e.svc.set_group_threshold(0.40).unwrap().group_threshold,
        0.40
    );
    assert_eq!(
        e.svc.set_group_threshold(0.70).unwrap().group_threshold,
        0.70
    );
    assert_eq!(json(&e)["groupThreshold"], 0.70);
    // 범위 밖·NaN 은 거부하고 저장값은 그대로
    for bad in [0.39, 0.71, f64::NAN, f64::INFINITY] {
        let err = e.svc.set_group_threshold(bad).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidInput, "{bad}");
    }
    assert_eq!(e.svc.status().unwrap().group_threshold, 0.70);
}

// Categories: Happy (결과 JSON 모양·이벤트) / Validation (없는 인물 -> not_found, 이벤트 없음)
#[test]
fn t_face_136_person_delete_result_shape_event_and_not_found() {
    // Arrange
    let e = env();

    // Act: 없는 인물
    let err = e.svc.delete_person(4242).unwrap_err();

    // Assert
    assert_eq!(err.code(), ErrorCode::NotFound);
    assert!(e.events("faces://changed").is_empty());
    let json = serde_json::to_value(PersonDeleteResult {
        released_faces: 2,
        changed_assets: 1,
    })
    .unwrap();
    assert_eq!(json["releasedFaces"], 2);
    assert_eq!(json["changedAssets"], 1);
}
