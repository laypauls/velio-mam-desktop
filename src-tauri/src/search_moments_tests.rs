// Categories: Happy (검색·병합·하이라이트) / Validation (인자·커서) / Business rule (필터 선적용·정렬·hybrid degraded·범위 통계) /
// Boundary (1,000 상한·페이지) / External (색인 준비 전)
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use mam_core::SharedClock;
use mam_core::query::{
    FolderScope, MomentMedia, MomentScope, MomentSort, QueryService, SearchFilters, SearchMode,
};
use mam_core::userdata::UserData;
use mam_db::{DbPool, Priority, SystemClock, migrate, open};
use serde_json::json;

use super::*;
use crate::error::{CommandError, ErrorCode};

struct Fx {
    _dir: tempfile::TempDir,
    pool: Arc<DbPool>,
    search: Arc<SearchService>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.search.shutdown();
    }
}

/// (start_ms, end_ms, text)
type Seg = (i64, i64, &'static str);

struct Media {
    id: i64,
    kind: &'static str,
    vol: i64,
    rel: &'static str,
    presence: &'static str,
    segs: Vec<Seg>,
    /// 전사 행을 만들지 않는다
    no_transcript: bool,
    status: &'static str,
}

fn media(id: i64, kind: &'static str, vol: i64, rel: &'static str, segs: Vec<Seg>) -> Media {
    Media {
        id,
        kind,
        vol,
        rel,
        presence: "present",
        segs,
        no_transcript: false,
        status: "active",
    }
}

fn insert(c: &rusqlite::Connection, m: &Media) {
    c.execute(
        "INSERT INTO media_assets (asset_id, media_type, file_size, modified_at, created_at, updated_at, status)
         VALUES (?1, ?2, 100, ?1 * 1000, 0, 0, ?3)",
        rusqlite::params![m.id, m.kind, m.status],
    )
    .unwrap();
    c.execute(
        "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at, presence)
         VALUES (?1, ?2, ?3, lower(?3), 0, ?4)",
        rusqlite::params![m.id, m.vol, m.rel, m.presence],
    )
    .unwrap();
    if !m.no_transcript {
        c.execute(
            "INSERT INTO transcripts (asset_id, language, text, engine, model, created_at)
             VALUES (?1, 'ko', 'x', 'e', 'm', 0)",
            [m.id],
        )
        .unwrap();
        let tid = c.last_insert_rowid();
        for (i, (s, e, t)) in m.segs.iter().enumerate() {
            c.execute(
                "INSERT INTO transcript_segments (transcript_id, seq, start_ms, end_ms, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![tid, i as i64, s, e, t],
            )
            .unwrap();
        }
    }
    c.execute(
        "INSERT INTO search_outbox (asset_id, revision, event_type, priority, created_at)
         VALUES (?1, 1, 'upsert', 0, 0)",
        [m.id],
    )
    .unwrap();
}

fn base_media() -> Vec<Media> {
    let mut missing = media(
        4,
        "video",
        1,
        "videos/sub/delta.mp4",
        vec![(0, 1_000, "예산 누락")],
    );
    missing.presence = "missing";
    let mut silent = media(6, "video", 1, "videos/silent.mp4", vec![]);
    silent.segs = vec![];
    let mut deleted = media(
        7,
        "video",
        1,
        "videos/deleted.mp4",
        vec![(0, 1_000, "예산 삭제")],
    );
    deleted.status = "deleted";
    let mut none = media(5, "video", 1, "videos/epsilon.mp4", vec![]);
    none.no_transcript = true;
    vec![
        media(
            1,
            "video",
            1,
            "videos/alpha.mp4",
            vec![
                (0, 1_000, "내년 예산을 확정했습니다"),
                (1_500, 2_500, "예산 회의를 시작합니다"),
                (30_000, 31_000, "다음 안건은 예산 보고"),
            ],
        ),
        media(
            2,
            "audio",
            1,
            "music/Beta.mp3",
            vec![(0, 2_000, "오늘 예산 이야기를 합니다")],
        ),
        media(
            3,
            "video",
            2,
            "usb/gamma.mp4",
            vec![(0, 1_000, "예산 검토")],
        ),
        missing,
        none,
        silent,
        deleted,
    ]
}

fn fixture() -> Fx {
    fixture_with(base_media(), |_| {})
}

fn fixture_with(items: Vec<Media>, prepare: impl FnOnce(&rusqlite::Connection)) -> Fx {
    let dir = tempfile::TempDir::new().unwrap();
    let db = dir.path().join("mam.sqlite");
    let mut conn = open(&db).unwrap();
    migrate(&mut conn, &dir.path().join("backups"), &SystemClock).unwrap();
    conn.execute_batch(
        "INSERT INTO volumes (volume_id, kind, volume_key, label, last_mount_point, availability, last_seen_at) VALUES
           (1, 'fixed', 'v1', 'Main', 'C:\\Media', 'online', 0),
           (2, 'removable', 'v2', 'USB', 'E:\\', 'offline', 0);
         INSERT INTO managed_folders (folder_id, volume_id, rel_root, path_key, display_path, created_at) VALUES
           (1, 1, 'videos', 'videos', 'C:\\Media\\videos', 0),
           (2, 1, 'music', 'music', 'C:\\Media\\music', 0);",
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    for m in &items {
        insert(&tx, m);
    }
    tx.commit().unwrap();
    prepare(&conn);
    drop(conn);
    start(dir, &db, "tantivy")
}

fn start(dir: tempfile::TempDir, db: &std::path::Path, index_name: &str) -> Fx {
    let pool = Arc::new(DbPool::open(db, 2).unwrap());
    let clock: SharedClock = Arc::new(SystemClock);
    let query = Arc::new(QueryService::new(Arc::clone(&pool), Arc::clone(&clock)));
    let search = SearchService::start(
        Arc::clone(&pool),
        clock,
        dir.path().join("indexes").join(index_name),
        query,
    );
    Fx {
        _dir: dir,
        pool,
        search,
    }
}

fn filters() -> SearchFilters {
    SearchFilters {
        media_types: vec![],
        include_offline: true,
        include_missing: false,
        captured_from: None,
        captured_to: None,
        size_min: None,
        size_max: None,
        duration_min_ms: None,
        duration_max_ms: None,
        folder: None,
        favorites_only: false,
        collection_id: None,
        tag_ids: vec![],
        person_ids: vec![],
        rating_min: None,
        rating_max: None,
        user_fields: vec![],
        struct_node: None,
        group_id: None,
    }
}

fn scope(media: MomentMedia) -> MomentScope {
    MomentScope {
        media,
        excluded_folder_ids: vec![],
    }
}

fn request(query: &str) -> MomentSearchRequest {
    MomentSearchRequest {
        query: query.to_string(),
        scope: scope(MomentMedia::All),
        filters: filters(),
        sort: MomentSort::Relevance,
        mode: None,
        moment_min_ms: None,
        moment_max_ms: None,
        limit: 30,
        cursor: None,
    }
}

/// 색인이 준비되고 `req` 가 `files` 개 파일을 돌려줄 때까지 기다린다 (최대 30초).
fn wait_files(fx: &Fx, req: &MomentSearchRequest, files: i64) -> MomentPage {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(p) = fx.search.search_moments(req)
            && p.total_files == files
        {
            return p;
        }
        assert!(
            Instant::now() < deadline,
            "moment index was not ready in time"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn asset_ids(p: &MomentPage) -> Vec<i64> {
    p.assets.iter().map(|a| a.asset_id).collect()
}

fn sorted_assets(p: &MomentPage) -> Vec<i64> {
    let mut v = asset_ids(p);
    v.sort_unstable();
    v
}

fn code_of(e: SearchFailure) -> ErrorCode {
    CommandError::from(e).code()
}

fn spans(p: &MomentPage, id: i64) -> Vec<(i64, i64)> {
    p.items
        .iter()
        .filter(|h| h.asset_id == id)
        .map(|h| (h.start_ms, h.end_ms))
        .collect()
}

fn slice(text: &str, r: [u32; 2]) -> String {
    let u: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16(&u[r[0] as usize..r[1] as usize]).unwrap()
}

fn set_setting(fx: &Fx, patch: serde_json::Value) {
    let map = patch.as_object().unwrap().clone();
    fx.pool
        .write(Priority::High, move |c| {
            Ok(mam_db::settings::update(c, &map))
        })
        .unwrap()
        .unwrap();
}

#[test]
fn t_moment_13_merges_adjacent_segments_and_highlights_in_utf16_after_nfkc() {
    // Arrange: 자산 1 은 앞 두 구간이 간격 500ms 라 한 장면, 셋째는 따로. 자산 10 은 이모지 + 전각 문자
    let mut items = base_media();
    items.push(media(
        10,
        "video",
        1,
        "videos/emoji.mp4",
        vec![(0, 1_000, "😀 ＡＢ 예산 확정")],
    ));
    let fx = fixture_with(items, |_| {});

    // Act
    let p = wait_files(&fx, &request("예산"), 4);

    // Assert: 병합 — 자산 1 은 2개 장면 (0~2500, 30000~31000)
    assert_eq!(spans(&p, 1), [(0, 2_500), (30_000, 31_000)]);
    let merged = p
        .items
        .iter()
        .find(|h| h.asset_id == 1 && h.start_ms == 0)
        .unwrap();
    assert_eq!(
        merged.text.as_deref(),
        Some("내년 예산을 확정했습니다 예산 회의를 시작합니다")
    );
    assert_eq!(merged.highlights.len(), 2);
    for r in &merged.highlights {
        assert!(slice(merged.text.as_deref().unwrap(), *r).starts_with("예산"));
    }
    // NFKC 정규화 문자열 + UTF-16 범위 (이모지 2유닛)
    let emoji = p.items.iter().find(|h| h.asset_id == 10).unwrap();
    assert_eq!(emoji.text.as_deref(), Some("😀 AB 예산 확정"));
    assert_eq!(
        slice(emoji.text.as_deref().unwrap(), emoji.highlights[0]),
        "예산"
    );
    // 모든 항목은 자막 출처
    assert!(
        p.items
            .iter()
            .all(|h| h.source == MomentSource::Subtitle && h.frame.is_none())
    );
    assert!(p.degraded.is_none());
}

#[test]
fn t_moment_14_scope_and_filters_apply_before_the_top_n() {
    // Arrange: 폴더 1(videos)=자산 1·4(missing)·5·6, 폴더 2(music)=자산 2, 자산 3 은 오프라인 USB
    let fx = fixture();
    let all = wait_files(&fx, &request("예산"), 3);
    assert_eq!(
        sorted_assets(&all),
        [1, 2, 3],
        "삭제·missing 은 제외, 오프라인은 포함"
    );

    // 유형 범위
    let mut r = request("예산");
    r.scope = scope(MomentMedia::Audio);
    assert_eq!(sorted_assets(&fx.search.search_moments(&r).unwrap()), [2]);
    r.scope = scope(MomentMedia::Video);
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&r).unwrap()),
        [1, 3]
    );

    // 제외 폴더 (사이드바 체크 해제)
    let mut r = request("예산");
    r.scope.excluded_folder_ids = vec![2];
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&r).unwrap()),
        [1, 3]
    );

    // 숨김 폴더 — 질의 시점에 반영 (재색인 없음)
    fx.pool
        .write(Priority::High, |c| {
            Ok(mam_core::scan::set_hidden(c, 1, true))
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&request("예산")).unwrap()),
        [2, 3]
    );
    // 숨김 + 제외 폴더의 합집합
    let mut r = request("예산");
    r.scope.excluded_folder_ids = vec![2];
    assert_eq!(sorted_assets(&fx.search.search_moments(&r).unwrap()), [3]);
    fx.pool
        .write(Priority::High, |c| {
            Ok(mam_core::scan::set_hidden(c, 1, false))
        })
        .unwrap()
        .unwrap();

    // 오프라인 제외 / missing 포함
    let mut r = request("예산");
    r.filters.include_offline = false;
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&r).unwrap()),
        [1, 2]
    );
    let mut r = request("예산");
    r.filters.include_missing = true;
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&r).unwrap()),
        [1, 2, 3, 4]
    );

    // 컬렉션
    let ud = UserData::new(Arc::clone(&fx.pool), Arc::new(SystemClock));
    let cid = ud.create_collection("장면").unwrap().collection_id;
    ud.add_to_collection(cid, &[1, 2]).unwrap();
    fx.search.wake();
    let mut r = request("예산");
    r.filters.collection_id = Some(cid);
    assert_eq!(sorted_assets(&wait_files(&fx, &r, 2)), [1, 2]);
}

#[test]
fn t_moment_15_invalid_requests_are_invalid_input_and_stale_cursors_are_rejected() {
    // Arrange
    let fx = fixture();
    wait_files(&fx, &request("예산"), 3);
    let bad = |f: &dyn Fn(&mut MomentSearchRequest)| {
        let mut r = request("예산");
        f(&mut r);
        code_of(fx.search.search_moments(&r).unwrap_err())
    };

    // Assert: 검증 실패는 모두 invalid_input
    let invalid = ErrorCode::InvalidInput;
    assert_eq!(bad(&|r| r.query = "   ".into()), invalid, "empty");
    assert_eq!(bad(&|r| r.query = "가".repeat(501)), invalid, "too long");
    assert_eq!(bad(&|r| r.query = "a\0b".into()), invalid, "NUL");
    assert_eq!(bad(&|r| r.limit = 0), invalid);
    assert_eq!(bad(&|r| r.limit = 101), invalid);
    assert_eq!(
        bad(&|r| r.filters.media_types = vec![mam_core::query::MediaKind::Video]),
        invalid
    );
    assert_eq!(
        bad(&|r| {
            r.filters.folder = Some(FolderScope {
                folder_id: 1,
                rel_path: None,
                recursive: true,
            })
        }),
        invalid
    );
    assert_eq!(bad(&|r| r.moment_min_ms = Some(-1)), invalid);
    assert_eq!(bad(&|r| r.moment_max_ms = Some(-1)), invalid);
    assert_eq!(
        bad(&|r| {
            r.moment_min_ms = Some(5_000);
            r.moment_max_ms = Some(1_000)
        }),
        invalid
    );
    assert_eq!(bad(&|r| r.scope.excluded_folder_ids = vec![-1]), invalid);
    assert_eq!(
        bad(&|r| r.scope.excluded_folder_ids = vec![1; 501]),
        invalid
    );
    // 경계: 100 은 허용, 장면 길이 min == max 허용
    let mut ok = request("예산");
    ok.limit = 100;
    ok.moment_min_ms = Some(0);
    ok.moment_max_ms = Some(0);
    assert!(fx.search.search_moments(&ok).is_ok());

    // 잘못된 커서 / 낡은 커서(세대·지문 불일치)
    assert_eq!(bad(&|r| r.cursor = Some("garbage".into())), invalid);
    assert_eq!(
        bad(&|r| r.cursor = Some(crate::moment_merge::encode_cursor(1, 2, 0))),
        invalid,
        "other generation"
    );
    let mut first = request("예산");
    first.limit = 1;
    let cursor = fx
        .search
        .search_moments(&first)
        .unwrap()
        .next_cursor
        .unwrap();
    let mut same = first.clone();
    same.cursor = Some(cursor.clone());
    assert!(
        fx.search.search_moments(&same).is_ok(),
        "same request accepts its cursor"
    );
    let mut other = request("회의");
    other.limit = 1;
    other.cursor = Some(cursor);
    assert_eq!(
        code_of(fx.search.search_moments(&other).unwrap_err()),
        invalid,
        "cursor from another query"
    );
}

#[test]
fn t_moment_16_pages_over_the_1000_cap_have_no_duplicates_or_gaps() {
    // Arrange: 자산 40개 x 구간 30개(10초 간격 — 병합 없음) = 원시 히트 1,200 > 1,000
    let mut items = Vec::new();
    let texts: &'static [&'static str] = &["회의 안건 정리"; 30];
    for id in 1..=40i64 {
        let rel: &'static str = Box::leak(format!("videos/bulk{id}.mp4").into_boxed_str());
        let segs = texts
            .iter()
            .enumerate()
            .map(|(i, t)| (i as i64 * 10_000, i as i64 * 10_000 + 1_000, *t))
            .collect();
        items.push(media(id, "video", 1, rel, segs));
    }
    let fx = fixture_with(items, |_| {});
    let mut whole = request("회의");
    whole.limit = 100;
    // 상위 1,000 은 (점수 동점이면 asset_id 순) 결정적이다: 자산 1..33 의 990 구간 + 자산 34 의 10 구간 = 34 파일
    let all = wait_files(&fx, &whole, 34).total_files;
    assert_eq!(all, 34);
    let whole = fx.search.search_moments(&whole).unwrap();

    // Assert: 상한
    assert!(whole.total_is_capped, "1,200 raw hits are capped at 1,000");
    assert_eq!(whole.total as usize, whole.items.len());
    assert!(whole.total <= 1_000);

    // Act: 7개씩 끝까지 넘긴다
    let mut seen: Vec<(i64, i64)> = Vec::new();
    let mut pages = 0;
    let mut req = request("회의");
    req.limit = 7;
    loop {
        let p = fx.search.search_moments(&req).unwrap();
        pages += 1;
        assert_eq!(p.total, whole.total);
        assert!(p.assets.len() <= 7);
        seen.extend(p.items.iter().map(|h| (h.asset_id, h.start_ms)));
        match p.next_cursor {
            Some(c) => req.cursor = Some(c),
            None => break,
        }
    }

    // Assert: 중복·누락 없음, 마지막 페이지의 nextCursor = None
    assert_eq!(pages, 5);
    let unique: BTreeSet<_> = seen.iter().copied().collect();
    assert_eq!(unique.len(), seen.len(), "no duplicates");
    let expected: BTreeSet<_> = whole
        .items
        .iter()
        .map(|h| (h.asset_id, h.start_ms))
        .collect();
    assert_eq!(unique, expected, "no gaps");
}

#[test]
fn t_moment_17_sort_by_file_name_captured_at_and_relevance_ties() {
    // Arrange: 파일명 alpha < beta < gamma, 촬영일 1=최신 / 2=오래됨 / 3=없음(수정일이 가장 최신)
    let mut items = base_media();
    items.push(media(
        8,
        "video",
        1,
        "videos/tie-b.mp4",
        vec![(0, 1_000, "동점 문장입니다")],
    ));
    items.push(media(
        9,
        "video",
        1,
        "videos/tie-a.mp4",
        vec![(0, 1_000, "동점 문장입니다")],
    ));
    let fx = fixture_with(items, |c| {
        c.execute_batch(
            "INSERT INTO media_metadata (asset_id, captured_at) VALUES (1, 1700000000000), (2, 1600000000000);
             UPDATE media_assets SET modified_at = 1750000000000 WHERE asset_id = 3;",
        )
        .unwrap();
    });
    let base = request("예산");
    wait_files(&fx, &base, 3);

    // 파일명 (NFC·소문자 — `Beta.mp3` 도 beta 로 비교)
    let mut r = base.clone();
    r.sort = MomentSort::FileName;
    assert_eq!(asset_ids(&fx.search.search_moments(&r).unwrap()), [1, 2, 3]);

    // 촬영일 내림차순 — 대체 설정이 `modified`(기본)이면 촬영일 없는 자산은 수정일로 정렬
    r.sort = MomentSort::CapturedAt;
    assert_eq!(asset_ids(&fx.search.search_moments(&r).unwrap()), [3, 1, 2]);
    // 대체 없음이면 촬영일 없는 자산은 마지막
    set_setting(&fx, json!({"capturedAtFallback": "none"}));
    assert_eq!(asset_ids(&fx.search.search_moments(&r).unwrap()), [1, 2, 3]);

    // 관련도 동점은 asset_id 오름차순 (같은 텍스트 = 같은 점수)
    let mut r = request("동점");
    r.sort = MomentSort::Relevance;
    assert_eq!(asset_ids(&wait_files(&fx, &r, 2)), [8, 9]);
    // 묶음 안은 항상 시각 오름차순
    let p = fx.search.search_moments(&request("예산")).unwrap();
    let a1 = spans(&p, 1);
    assert!(a1.windows(2).all(|w| w[0].0 < w[1].0));
}

#[test]
fn t_moment_18_hybrid_is_keyword_with_degraded_flag() {
    let fx = fixture();
    let keyword = wait_files(&fx, &request("예산"), 3);
    let mut r = request("예산");
    r.mode = Some(SearchMode::Hybrid);

    let hybrid = fx.search.search_moments(&r).unwrap();

    assert_eq!(hybrid.degraded, Some(true));
    assert_eq!(hybrid.items, keyword.items, "same results as keyword");
    assert_eq!(hybrid.assets, keyword.assets);
    r.mode = Some(SearchMode::Keyword);
    assert_eq!(fx.search.search_moments(&r).unwrap().degraded, None);
    let json = serde_json::to_value(&keyword).unwrap();
    assert!(json.get("degraded").is_none(), "omitted when not degraded");
}

#[test]
fn t_moment_19_not_ready_index_is_index_not_ready() {
    // Arrange: 색인 폴더를 일반 파일로 막아 워커가 열지 못하게 한다 (검색 불가 상태)
    let dir = tempfile::TempDir::new().unwrap();
    let db = dir.path().join("mam.sqlite");
    let mut conn = open(&db).unwrap();
    migrate(&mut conn, &dir.path().join("backups"), &SystemClock).unwrap();
    drop(conn);
    std::fs::create_dir_all(dir.path().join("indexes")).unwrap();
    std::fs::write(dir.path().join("indexes").join("blocked"), b"not a folder").unwrap();
    let fx = start(dir, &db, "blocked");

    // Act / Assert
    assert_eq!(
        code_of(fx.search.search_moments(&request("예산")).unwrap_err()),
        ErrorCode::IndexNotReady
    );
    let cov = MomentCoverageRequest {
        scope: scope(MomentMedia::All),
        filters: filters(),
    };
    assert_eq!(
        code_of(fx.search.moment_coverage(&cov).unwrap_err()),
        ErrorCode::IndexNotReady
    );
    // 구간 핸들만 준비되지 않은 경우도 같은 코드로 변환된다
    let not_ready = mam_search::segments::SegmentHandle::new()
        .top_hits("예산", Arc::new(|_| true), 10)
        .unwrap_err();
    assert_eq!(code_of(not_ready.into()), ErrorCode::IndexNotReady);
}

#[test]
fn t_moment_20_coverage_counts_scope_silent_transcripts_and_ignores_deleted() {
    // Arrange: 허용 자산(동영상·음성, missing·삭제 제외) = 1,2,3,5,6 / 전사 = 1,2,3,6(무음 — 구간 0개) (+ 삭제된 7 은 제외)
    let mut items = base_media();
    // 자산 6 은 구간이 0개인 전사 (insert 가 전사 행을 만든다)
    items.iter_mut().for_each(|m| {
        if m.id == 6 {
            m.segs = vec![];
        }
    });
    let fx = fixture_with(items, |_| {});
    wait_files(&fx, &request("예산"), 3);
    let cov = |scope: MomentScope, f: SearchFilters| {
        fx.search
            .moment_coverage(&MomentCoverageRequest { scope, filters: f })
            .unwrap()
    };

    // Assert
    let all = cov(scope(MomentMedia::All), filters());
    assert_eq!((all.subtitled, all.total), (4, 5));
    let audio = cov(scope(MomentMedia::Audio), filters());
    assert_eq!((audio.subtitled, audio.total), (1, 1));
    let mut s = scope(MomentMedia::All);
    s.excluded_folder_ids = vec![2];
    let no_music = cov(s, filters());
    assert_eq!((no_music.subtitled, no_music.total), (3, 4));
    let mut f = filters();
    f.include_offline = false;
    let online = cov(scope(MomentMedia::All), f);
    assert_eq!((online.subtitled, online.total), (3, 4));

    // 검증: 유형·폴더 지정은 거부
    let mut f = filters();
    f.media_types = vec![mam_core::query::MediaKind::Audio];
    let err = fx
        .search
        .moment_coverage(&MomentCoverageRequest {
            scope: scope(MomentMedia::All),
            filters: f,
        })
        .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::InvalidInput);
}

#[test]
fn t_moment_21_coverage_query_scans_transcripts_only() {
    let fx = fixture();
    let plan: String = fx
        .pool
        .read(|c| {
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {TRANSCRIBED_ASSETS_SQL}"))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows.join(" | "))
        })
        .unwrap();
    assert!(plan.contains("transcripts"), "{plan}");
    assert!(!plan.contains("transcript_segments"), "{plan}");
    assert!(plan.contains("COVERING INDEX"), "{plan}");
}

#[test]
fn t_ipc_moment_01_request_and_response_match_the_typescript_contract_shape() {
    // 프론트가 보내는 JSON (선택 필드 생략) 을 그대로 읽는다
    let req: MomentSearchRequest = serde_json::from_value(json!({
        "query": "예산",
        "scope": {"media": "video", "excludedFolderIds": [2]},
        "filters": serde_json::to_value(filters()).unwrap(),
        "sort": "fileName",
        "limit": 30
    }))
    .unwrap();
    assert_eq!(req.scope.media, MomentMedia::Video);
    assert_eq!(req.sort, MomentSort::FileName);
    assert!(req.mode.is_none() && req.cursor.is_none() && req.moment_min_ms.is_none());
    let full: MomentSearchRequest = serde_json::from_value(json!({
        "query": "q", "scope": {"media": "all", "excludedFolderIds": []},
        "filters": serde_json::to_value(filters()).unwrap(),
        "sort": "capturedAt", "mode": "hybrid", "momentMinMs": 1000, "momentMaxMs": null,
        "limit": 1, "cursor": null
    }))
    .unwrap();
    assert_eq!(
        (full.sort, full.mode, full.moment_min_ms),
        (MomentSort::CapturedAt, Some(SearchMode::Hybrid), Some(1000))
    );
    // 알 수 없는 열거값은 거부
    assert!(
        serde_json::from_value::<MomentSearchRequest>(json!({
            "query": "q", "scope": {"media": "image", "excludedFolderIds": []},
            "filters": serde_json::to_value(filters()).unwrap(), "sort": "relevance", "limit": 1
        }))
        .is_err()
    );

    // 응답: 키 이름·하이라이트 모양
    let fx = fixture();
    let page = wait_files(&fx, &request("예산"), 3);
    let v = serde_json::to_value(&page).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "assets",
            "items",
            "nextCursor",
            "tookMs",
            "total",
            "totalFiles",
            "totalIsCapped"
        ]
    );
    let item = &v["items"][0];
    let mut item_keys: Vec<&str> = item
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    item_keys.sort_unstable();
    assert_eq!(
        item_keys,
        [
            "assetId",
            "endMs",
            "highlights",
            "source",
            "startMs",
            "text"
        ]
    );
    assert_eq!(item["source"], json!("subtitle"));
    assert!(item["highlights"][0].is_array());
    assert_eq!(
        serde_json::to_value(MomentCoverage {
            subtitled: 1,
            total: 2
        })
        .unwrap(),
        json!({"subtitled": 1, "total": 2})
    );
    assert_eq!(
        serde_json::to_value(mam_core::query::SubtitleExportResult {
            bytes_written: 3,
            inside_managed_folder: true
        })
        .unwrap(),
        json!({"bytesWritten": 3, "insideManagedFolder": true})
    );
    assert_eq!(
        serde_json::from_value::<mam_core::query::SubtitleExportFormat>(json!("vtt")).unwrap(),
        mam_core::query::SubtitleExportFormat::Vtt
    );
}

#[test]
fn t_libgrp_62d_scene_search_with_group_id_keeps_only_members_of_the_group_folders() {
    // Arrange: 폴더 1(videos)=자산 1·5·6(+missing 4), 폴더 2(music)=자산 2, 자산 3 은 폴더 밖(USB). 그룹 1 = videos, 2 = music, 3 = 연결 없음
    let fx = fixture();
    let all = wait_files(&fx, &request("예산"), 3);
    assert_eq!(sorted_assets(&all), [1, 2, 3]);
    fx.pool
        .write(Priority::High, |c| {
            Ok(c.execute_batch(
                "INSERT INTO library_groups (group_id, name, name_key, sort_order, created_at) VALUES
                   (1, 'V', 'v', 0, 0), (2, 'M', 'm', 1, 0), (3, 'E', 'e', 2, 0);
                 INSERT INTO library_group_folders (group_id, folder_id) VALUES (1, 1), (2, 2);",
            ))
        })
        .unwrap()
        .unwrap();
    let with_group = |g: i64| {
        let mut r = request("예산");
        r.filters.group_id = Some(g);
        fx.search.search_moments(&r)
    };

    // Act / Assert: 그룹 소속 파일만 (전역에서는 [1, 2, 3])
    assert_eq!(sorted_assets(&with_group(1).unwrap()), [1]);
    assert_eq!(sorted_assets(&with_group(2).unwrap()), [2]);
    let empty = with_group(3).unwrap();
    assert_eq!(
        (empty.total_files, empty.items.len()),
        (0, 0),
        "no linked folder -> empty, not an error"
    );
    // 범위·제외 폴더와 결합: 그룹 1 에서 음성만 -> 비어 있다
    let mut r = request("예산");
    r.filters.group_id = Some(1);
    r.scope = scope(MomentMedia::Audio);
    assert_eq!(
        sorted_assets(&fx.search.search_moments(&r).unwrap()),
        Vec::<i64>::new()
    );
    // 숨김 폴더는 그룹에서도 빠진다 (연결은 유지)
    fx.pool
        .write(Priority::High, |c| {
            Ok(mam_core::scan::set_hidden(c, 1, true))
        })
        .unwrap()
        .unwrap();
    assert_eq!(with_group(1).unwrap().total_files, 0);
    // 없는 그룹 / 잘못된 번호
    assert_eq!(code_of(with_group(999).unwrap_err()), ErrorCode::NotFound);
    assert_eq!(code_of(with_group(0).unwrap_err()), ErrorCode::InvalidInput);
}

#[test]
fn t_moment_15_recent_search_limits_match_the_query_limit() {
    // 설정 검증(mam-db)은 mam-core 를 모르므로 같은 값임을 여기서 고정한다
    assert_eq!(mam_db::settings::SCENE_RECENT_MAX_CHARS, MAX_QUERY_CHARS);
}
