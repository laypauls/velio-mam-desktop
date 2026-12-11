//! TMDB 응답의 AI 사용 금지 가드 (T-tmdb-ai-01 ~ 03, 약관 §1.C·명세 §9) — TMDB 텍스트·포스터는 AI·검색 색인 경로에 닿지 않는다.
//!
//! 분류: Business rule (정적: AI 경로 소스가 TMDB 를 참조하지 않음 / 동작: 외부 AI 요청에 표지 없음 / 불변: TMDB 쓰기가 outbox·revision 을 건드리지 않음)

use std::fs;
use std::path::{Path, PathBuf};

use crate::ai_env::AiEnv;
use crate::plugin_image_support::png;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};
use crate::tmdb_support::{TmdbEnv, ToggleScope, body, ok};

use mam_core::jobs::JobOutcome;
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::plugin_settings::{self, META_CONSENT};
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::cache::{NewCache, cache_put};
use mam_db::tmdb::links::{LinkState, link_upsert_auto};

const SENTINEL_OVERVIEW: &str = "SENTINEL_TMDB_OVERVIEW";
const SENTINEL_TITLE: &str = "SENTINEL_TMDB_TITLE";

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            source_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn t_tmdb_ai_01_ai_search_and_vector_sources_never_reference_tmdb_or_plugin_images() {
    // Arrange: AI 작업·저장, 외부 AI 어댑터, 검색, 벡터, 앱의 AI 모듈
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dirs = [
        root.join("src/ai_jobs"),
        root.join("src/ai_store"),
        root.join("../mam-ai/src"),
        root.join("../mam-search/src"),
        root.join("../mam-vector/src"),
        root.join("../../src-tauri/src/ai"),
    ];

    for dir in &dirs {
        // Act
        let mut files = Vec::new();
        source_files(dir, &mut files);

        // Assert: 대상 파일을 1개 이상 읽었고, 어디에도 참조가 없다
        assert!(!files.is_empty(), "no source read under {}", dir.display());
        for f in files {
            let text = fs::read_to_string(&f)
                .unwrap()
                .replace("\r\n", "\n")
                .to_lowercase();
            for needle in ["tmdb", "plugin_images"] {
                assert!(
                    !text.contains(needle),
                    "{} references `{needle}` — TMDB data must not reach AI/search paths",
                    f.display()
                );
            }
        }
    }
}

#[test]
fn t_tmdb_ai_02_external_ai_request_for_a_linked_nodes_asset_carries_no_tmdb_text() {
    // Arrange: 외부 AI 동의 ON 환경의 이미지 자산 → 구성 노드에 소속 → 노드가 TMDB 와 연결되고 상세 캐시에 표지 문자열이 있다 (TMDB 동의 행 ON)
    let e = AiEnv::new();
    let asset = e.add_asset("image");
    e.w(move |c, _| {
        let tx = c.transaction().unwrap();
        let pr = ensure(&tx, "app.velio.tmdb-mapper").unwrap();
        let vr = ensure_provider(&tx, pr, "series").unwrap();
        let node = ensure_path(
            &tx,
            pr,
            vr,
            &[PathStep {
                key: "forest",
                title: "Forest",
                sort_key: None,
            }],
            1,
        )
        .unwrap();
        record_member(
            &tx,
            pr,
            vr,
            asset,
            &MemberRecord {
                node_id: Some(node),
                sort_key: "",
                label: None,
                confidence: 1.0,
                seen: None,
            },
            1,
        )
        .unwrap();
        plugin_settings::put(
            &tx,
            META_CONSENT,
            "app.velio.tmdb-mapper",
            r#"{"v":1,"source":"tmdb","at":1}"#,
        )
        .unwrap();
        link_upsert_auto(&tx, pr, vr, "forest", LinkState::Linked, Some((MediaType::Tv, 1399)), 1).unwrap();
        let detail = serde_json::json!({
            "id": 1399, "type": "tv", "title": SENTINEL_TITLE, "originalTitle": SENTINEL_TITLE, "year": 2011,
            "genres": ["드라마"], "overview": SENTINEL_OVERVIEW, "voteAverage": 8.0, "voteCount": 9,
            "numberOfSeasons": 1, "seasons": [], "posterPath": null, "cast": ["SENTINEL_TMDB_ACTOR"]
        });
        cache_put(
            &tx,
            pr,
            &NewCache {
                cache_key: "d1:tv:1399:ko-KR",
                kind: "tv",
                status: "ok",
                body: Some(&detail.to_string()),
                fetched_at: 1,
                refresh_after: i64::MAX / 2,
                expires_at: i64::MAX / 2,
            },
        )
        .unwrap();
        tx.commit().unwrap();
    });
    e.queue_all(asset, None, false);

    // Act: 외부 AI 분석 실행 (스텁 전송이 요청을 캡처한다)
    let out = e.run_next(&|| false).unwrap();

    // Assert: 분석은 외부로 나갔고(요청 1건), 캡처한 요청 어디에도 표지가 없다. 저장된 분석에도 없다
    assert_eq!(out, Ok(JobOutcome::Done));
    let calls = e.ext.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "외부 전송이 실제로 일어났다");
    let dump = format!("{calls:?}");
    assert!(!dump.contains("SENTINEL_TMDB"), "{dump}");
    let analysis_text: String = e.env.read(|c| {
        c.query_row(
            "SELECT description || ' ' || keywords || ' ' || ocr_text || ' ' || summary FROM ai_analyses LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
    });
    assert!(!analysis_text.contains("SENTINEL_TMDB"), "{analysis_text}");
    // TMDB 쪽 값은 그대로 (AI 분석이 TMDB 표를 바꾸지 않았다)
    assert_eq!(
        e.env
            .count("SELECT COUNT(*) FROM tmdb_cache WHERE body LIKE '%SENTINEL_TMDB_OVERVIEW%'"),
        1
    );
}

#[test]
fn t_tmdb_ai_03_tmdb_writes_never_touch_search_outbox_or_asset_revisions() {
    // Arrange: 그룹 판정 통과 + 게이트 ON, 검색 미스·연결 고정·상세·포스터·철회까지 TMDB 쓰기 경로 전부
    let s = SEnv::new();
    let t = TmdbEnv::on(
        std::sync::Arc::clone(&s.pool),
        s.dir.path(),
        std::sync::Arc::new(crate::common::env::AtomicClock::new()),
        ToggleScope::new(true),
        mam_core::tmdb::worker::WorkerTuning::default(),
        None,
    );
    t.install(PLUGIN);
    t.keys.set(PLUGIN, Some(crate::tmdb_support::KEY));
    t.grants.lock().unwrap().insert(PLUGIN.to_owned());
    t.service.set_consent(PLUGIN, true).unwrap();
    let node = s.node(&["k1"]);
    let asset = s.asset_of("A/x.mkv", "video");
    s.member(asset, Some(node), "", 1.0);
    let snapshot = || {
        (
            t.count("SELECT COUNT(*) FROM search_outbox"),
            t.count("SELECT COALESCE(SUM(revision), 0) FROM media_assets"),
            t.count("SELECT COALESCE(MAX(event_id), 0) FROM search_outbox"),
        )
    };
    let before = snapshot();
    t.http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![body::tv(1399, "숲", "2011-04-17")])),
    );
    t.http.set(
        "/3/tv/1399",
        None,
        ok(body::detail_tv(1399, "숲", "줄거리", Some("/p.jpg"))),
    );
    t.fetcher.set(
        "https://image.tmdb.org/t/p/w342/p.jpg",
        Ok(png(20, 20, [1, 2, 3])),
    );

    // Act: 미스 → 조회 → 대기 자산 재대기, 사용자 고정 → 상세·포스터, 고정 해제, 캐시 비우기, 철회
    t.miss_search(PLUGIN, "숲", "ko-KR", asset);
    t.core.flush();
    t.advance(21_000);
    t.core.tick();
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();
    t.core.tick();
    assert!(
        t.count("SELECT COUNT(*) FROM tmdb_cache") >= 2,
        "쓰기 경로가 실제로 실행됐다"
    );
    assert!(t.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'") >= 1);
    t.service.reset_link(PLUGIN, PROVIDER, node).unwrap();
    t.service.clear_cache(PLUGIN).unwrap();
    t.service.set_consent(PLUGIN, false).unwrap();

    // Assert: outbox 행 수·마지막 이벤트 id·자산 revision 합계가 그대로
    assert_eq!(snapshot(), before);
}
