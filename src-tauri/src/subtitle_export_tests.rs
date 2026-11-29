// Categories: Happy (저장·바이트 수) / Business rule (관리 폴더 새 파일만·원본 불변·보호 경로 거부) / Validation (경로 모양·확장자) /
// External (읽기 전용·부모 없음·임시 파일 정리) / Boundary (빈 전사·큐 전처리)
use std::fs;
use std::path::{Path, PathBuf};

use mam_db::{DbPool, SystemClock, migrate, open};

use super::*;

struct Fx {
    _tmp: tempfile::TempDir,
    pool: DbPool,
    /// 관리 폴더 루트 (원본 영상이 있다)
    managed: PathBuf,
    /// 관리 폴더 밖 쓰기 가능한 폴더
    out: PathBuf,
    protected: Vec<PathBuf>,
    video: PathBuf,
}

const ORIGINAL: &[u8] = b"ORIGINAL-VIDEO-BYTES";

fn fixture() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let managed = root.join("Media").join("video");
    let out = root.join("out");
    let data = root.join("MAMData");
    fs::create_dir_all(&managed).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(data.join("backups")).unwrap();
    fs::create_dir_all(root.join("db")).unwrap();
    let video = managed.join("clip.mp4");
    fs::write(&video, ORIGINAL).unwrap();

    let db = root.join("db").join("mam.sqlite");
    let mut conn = open(&db).unwrap();
    migrate(&mut conn, &root.join("backups"), &SystemClock).unwrap();
    conn.execute(
        "INSERT INTO volumes (volume_id, kind, volume_key, label, last_mount_point, availability, last_seen_at)
         VALUES (1, 'fixed', 'v1', 'Main', ?1, 'online', 0)",
        [root.join("Media").to_str().unwrap()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO managed_folders (folder_id, volume_id, rel_root, path_key, display_path, created_at)
         VALUES (1, 1, 'video', 'video', ?1, 0)",
        [managed.to_str().unwrap()],
    )
    .unwrap();
    // 1 = 정상 전사(큐 전처리 대상 포함), 2 = 전사 없음, 3 = 삭제된 자산(전사 있음), 4 = 구간 0개인 전사
    for (id, status) in [(1, "active"), (2, "active"), (3, "deleted"), (4, "active")] {
        conn.execute(
            "INSERT INTO media_assets (asset_id, media_type, file_size, modified_at, created_at, updated_at, status)
             VALUES (?1, 'video', 10, 0, 0, 0, ?2)",
            rusqlite::params![id, status],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
             VALUES (?1, 1, 'video/clip' || ?1 || '.mp4', 'video/clip' || ?1 || '.mp4', 0)",
            [id],
        )
        .unwrap();
    }
    for id in [1, 3, 4] {
        conn.execute(
            "INSERT INTO transcripts (asset_id, language, text, engine, model, created_at)
             VALUES (?1, 'ko', 'x', 'e', 'm', 0)",
            [id],
        )
        .unwrap();
    }
    let cues: [(i64, i64, &str); 4] = [
        (1, 0, "  안녕하세요  "),
        (1, 1, "   "),
        (1, 2, "a & b\n\n  <i>x</i>  \n"),
        (3, 0, "삭제된 자산"),
    ];
    for (asset, seq, text) in cues {
        let tid: i64 = conn
            .query_row(
                "SELECT transcript_id FROM transcripts WHERE asset_id = ?1",
                [asset],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO transcript_segments (transcript_id, seq, start_ms, end_ms, text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![tid, seq, seq * 2_000, seq * 2_000 + 1_500, text],
        )
        .unwrap();
    }
    drop(conn);
    Fx {
        pool: DbPool::open(&db, 1).unwrap(),
        protected: vec![data.clone(), data.join("backups")],
        _tmp: tmp,
        managed,
        out,
        video,
    }
}

fn run(
    fx: &Fx,
    asset: i64,
    format: SubtitleExportFormat,
    path: &Path,
) -> Result<SubtitleExportResult, CommandError> {
    export_subtitle(
        &fx.pool,
        &fx.protected,
        asset,
        format,
        path.to_str().unwrap(),
    )
}

fn leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".mamtmp"))
        .collect()
}

fn message(e: &CommandError) -> String {
    serde_json::to_value(e).unwrap()["message"]
        .as_str()
        .unwrap()
        .to_string()
}

fn mtime(p: &Path) -> std::time::SystemTime {
    fs::metadata(p).unwrap().modified().unwrap()
}

const SRT: SubtitleExportFormat = SubtitleExportFormat::Srt;
const VTT: SubtitleExportFormat = SubtitleExportFormat::Vtt;

#[test]
fn t_subexport_03_writes_cleaned_cues_and_reports_bytes_without_temp_files() {
    // Arrange
    let fx = fixture();
    let srt = fx.out.join("clip.ko.srt");
    let vtt = fx.out.join("clip.ko.vtt");

    // Act
    let r_srt = run(&fx, 1, SRT, &srt).unwrap();
    let r_vtt = run(&fx, 1, VTT, &vtt).unwrap();

    // Assert: 바이트 수·관리 폴더 밖·임시 파일 없음
    let srt_bytes = fs::read(&srt).unwrap();
    assert_eq!(r_srt.bytes_written as usize, srt_bytes.len());
    assert!(!r_srt.inside_managed_folder);
    assert_eq!(
        r_vtt.bytes_written as usize,
        fs::metadata(&vtt).unwrap().len() as usize
    );
    assert!(leftovers(&fx.out).is_empty());
    // 큐 전처리: trim·빈 줄 접기·빈 큐 제외 (두 번째 구간은 사라진다)
    let srt_text = String::from_utf8(srt_bytes).unwrap();
    assert!(srt_text.starts_with('\u{feff}'));
    assert!(srt_text.contains("1\n00:00:00,000 --> 00:00:01,500\n안녕하세요\n\n"));
    assert!(srt_text.contains(
        "2\n00:00:04,000 --> 00:00:05,500\na & b\n\u{2039}i\u{203a}x\u{2039}/i\u{203a}\n\n"
    ));
    let vtt_text = fs::read_to_string(&vtt).unwrap();
    assert!(vtt_text.starts_with("WEBVTT\n\n"));
    assert!(
        vtt_text.contains("00:00:04.000 --> 00:00:05.500\na &amp; b\n&lt;i&gt;x&lt;/i&gt;\n\n")
    );
}

#[test]
fn t_subexport_02_empty_transcript_writes_header_only() {
    let fx = fixture();
    let srt = fx.out.join("empty.srt");
    let vtt = fx.out.join("empty.vtt");

    run(&fx, 4, SRT, &srt).unwrap();
    run(&fx, 4, VTT, &vtt).unwrap();

    assert_eq!(fs::read(&srt).unwrap(), "\u{feff}".as_bytes());
    assert_eq!(fs::read(&vtt).unwrap(), b"WEBVTT\n\n");
}

#[test]
fn t_subexport_04_inside_managed_folder_is_flagged_and_original_media_is_untouched() {
    // Arrange
    let fx = fixture();
    let before_mtime = mtime(&fx.video);
    let dest = fx.managed.join("clip.ko.srt");

    // Act
    let r = run(&fx, 1, SRT, &dest).unwrap();

    // Assert: 관리 폴더 안은 허용 + 표시, 같은 폴더 원본 영상은 내용·수정 시각 불변
    assert!(r.inside_managed_folder);
    assert!(dest.is_file());
    assert_eq!(fs::read(&fx.video).unwrap(), ORIGINAL);
    assert_eq!(mtime(&fx.video), before_mtime);
    assert!(leftovers(&fx.managed).is_empty());
}

#[test]
fn t_subexport_05_app_data_and_backup_folders_are_rejected() {
    let fx = fixture();
    for dir in &fx.protected {
        let dest = dir.join("sub.srt");

        let err = run(&fx, 1, SRT, &dest).unwrap_err();

        assert_eq!(err.code(), ErrorCode::InvalidInput, "{dest:?}");
        assert!(!dest.exists());
        assert!(leftovers(dir).is_empty());
        assert!(
            !message(&err).contains(dest.to_str().unwrap()),
            "no path in message"
        );
    }
}

#[test]
fn t_subexport_06_extension_must_match_the_format() {
    let fx = fixture();
    for (format, name) in [
        (SRT, "a.vtt"),
        (VTT, "a.srt"),
        (SRT, "a.exe"),
        (SRT, "a.txt"),
        (SRT, "noext"),
        (VTT, "a.srt.vtt.exe"),
    ] {
        let dest = fx.out.join(name);
        let err = run(&fx, 1, format, &dest).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidInput, "{name}");
        assert!(!dest.exists());
    }
    // 대소문자는 구분하지 않는다
    assert!(run(&fx, 1, SRT, &fx.out.join("UPPER.SRT")).is_ok());
}

#[test]
fn t_subexport_07_missing_parent_is_invalid_input_and_read_only_target_is_io_without_temp_files() {
    // Arrange
    let fx = fixture();

    // 부모 폴더 없음
    let err = run(&fx, 1, SRT, &fx.out.join("nope").join("a.srt")).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidInput);

    // 읽기 전용 기존 파일(관리 폴더 밖) - 덮어쓰기가 거부된다
    let target = fx.out.join("ro.srt");
    fs::write(&target, b"keep me").unwrap();
    let mut perm = fs::metadata(&target).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&target, perm.clone()).unwrap();

    let err = run(&fx, 1, SRT, &target).unwrap_err();

    // Assert: io 코드, 원본 그대로, 임시 파일 정리
    assert_eq!(err.code(), ErrorCode::Io);
    assert_eq!(fs::read(&target).unwrap(), b"keep me");
    assert!(leftovers(&fx.out).is_empty());
    assert!(!message(&err).contains(target.to_str().unwrap()));
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    fs::set_permissions(&target, perm).unwrap();
}

#[test]
fn t_subexport_08_missing_deleted_or_unknown_assets_are_not_found() {
    let fx = fixture();
    for asset in [2, 3, 99, -1] {
        let dest = fx.out.join(format!("a{asset}.srt").replace('-', "m"));
        let err = run(&fx, asset, SRT, &dest).unwrap_err();
        assert_eq!(err.code(), ErrorCode::NotFound, "asset {asset}");
        assert!(!dest.exists(), "nothing is written");
    }
}

#[test]
fn t_subexport_09_managed_folder_never_overwrites_but_outside_overwrites_atomically() {
    let fx = fixture();

    // 관리 폴더 안: 같은 이름이 있으면 거부, 기존 파일 불변
    let inside = fx.managed.join("existing.ko.srt");
    fs::write(&inside, b"user file").unwrap();
    let before = mtime(&inside);
    let err = run(&fx, 1, SRT, &inside).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidInput);
    assert_eq!(message(&err), EXISTS_IN_MANAGED);
    assert_eq!(fs::read(&inside).unwrap(), b"user file");
    assert_eq!(mtime(&inside), before);
    assert!(leftovers(&fx.managed).is_empty());
    // 관리 폴더 안의 다른(대소문자만 다른) 이름도 같은 파일이다 (Windows) - 거부
    let upper = fx.managed.join("EXISTING.KO.SRT");
    assert_eq!(
        run(&fx, 1, SRT, &upper).unwrap_err().code(),
        ErrorCode::InvalidInput
    );
    assert_eq!(fs::read(&inside).unwrap(), b"user file");

    // 관리 폴더 밖: 대화상자 확인 뒤 원자적 덮어쓰기 허용
    let outside = fx.out.join("existing.srt");
    fs::write(&outside, b"old").unwrap();
    let r = run(&fx, 1, SRT, &outside).unwrap();
    assert!(!r.inside_managed_folder);
    assert_eq!(fs::read(&outside).unwrap().len() as i64, r.bytes_written);
    assert!(leftovers(&fx.out).is_empty());
    // 원본 영상은 어느 경우에도 그대로
    assert_eq!(fs::read(&fx.video).unwrap(), ORIGINAL);
}

#[test]
fn t_subexport_10_relative_nul_reserved_and_directory_targets_are_rejected() {
    let fx = fixture();
    let out = fx.out.to_str().unwrap().to_string();
    let dir_target = fx.out.join("folder.srt");
    fs::create_dir(&dir_target).unwrap();
    let cases = [
        String::new(),
        "relative.srt".to_string(),
        r"..\up.srt".to_string(),
        format!("{out}\\a\0b.srt"),
        format!("{out}\\NUL.srt"),
        format!("{out}\\com1.srt"),
        format!("{out}\\a:b.srt"),
        format!("{out}\\a*b.srt"),
        format!("{out}\\a?.srt"),
        dir_target.to_str().unwrap().to_string(),
    ];
    for path in cases {
        let err = export_subtitle(&fx.pool, &fx.protected, 1, SRT, &path).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidInput, "{path:?}");
        assert!(
            !message(&err).contains(&out),
            "no path in message: {path:?}"
        );
    }
    assert!(dir_target.is_dir());
    assert!(leftovers(&fx.out).is_empty());
}

/// 프론트가 분기하는 사유 문자열 - 바뀌면 계약 변경이다 (경로를 싣지 않는다).
#[test]
fn t_subexport_11_invalid_input_messages_are_exact_contract_strings() {
    let fx = fixture();
    let out = fx.out.to_str().unwrap().to_string();
    let msg = |path: &str, format| {
        let e = export_subtitle(&fx.pool, &fx.protected, 1, format, path).unwrap_err();
        assert_eq!(e.code(), ErrorCode::InvalidInput, "{path}");
        message(&e)
    };
    // 관리 폴더 안 충돌 (사유 키)
    let existing = fx.managed.join("exists.srt");
    fs::write(&existing, b"user").unwrap();
    assert_eq!(
        msg(existing.to_str().unwrap(), SRT),
        "exists_in_managed_folder"
    );
    // MAMData·백업 폴더 겹침 (둘 다 같은 문구)
    for dir in &fx.protected {
        let p = dir.join("a.srt");
        assert_eq!(
            msg(p.to_str().unwrap(), SRT),
            "destPath is inside the app data folder"
        );
    }
    // 경로 모양
    assert_eq!(msg("", SRT), "destPath is empty or contains NUL");
    assert_eq!(msg("rel.srt", SRT), "destPath must be absolute");
    assert_eq!(
        msg(&format!("{out}\\a.vtt"), SRT),
        "destPath extension does not match the provider"
    );
    assert_eq!(
        msg(&format!("{out}\\a?.srt"), SRT),
        "destPath file name has invalid characters"
    );
    assert_eq!(
        msg(&format!("{out}\\NUL.srt"), SRT),
        "destPath file name is a reserved device name"
    );
    assert_eq!(
        msg(&format!("{out}\\nope\\a.srt"), SRT),
        "destPath parent folder does not exist"
    );
    fs::create_dir(fx.out.join("d.srt")).unwrap();
    assert_eq!(
        msg(&format!("{out}\\d.srt"), SRT),
        "destPath is a directory"
    );
    // 그 밖의 코드
    let e =
        export_subtitle(&fx.pool, &fx.protected, 99, SRT, &format!("{out}\\z.srt")).unwrap_err();
    assert_eq!(
        (e.code(), message(&e).as_str()),
        (ErrorCode::NotFound, "asset or transcript not found")
    );
}

/// 이동 시점에 같은 이름이 생긴 경쟁(`AlreadyExists`)은 사전 확인과 같은 사유로 응답한다. 다른 오류는 그대로 변환된다.
#[test]
fn t_subexport_12_new_only_collision_maps_to_the_same_reason_and_other_errors_pass_through() {
    let e = new_only_error(ExportError::Io(std::io::Error::from(
        std::io::ErrorKind::AlreadyExists,
    )));
    assert_eq!(e.code(), ErrorCode::InvalidInput);
    assert_eq!(message(&e), EXISTS_IN_MANAGED);

    let e = new_only_error(ExportError::Io(std::io::Error::from(
        std::io::ErrorKind::PermissionDenied,
    )));
    assert_eq!(e.code(), ErrorCode::Io);
    let e = new_only_error(ExportError::InvalidInput("destPath is a directory"));
    assert_eq!(message(&e), "destPath is a directory");
}
