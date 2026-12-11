// MAM 플러그인 API v1 (apiVersion 1) 타입 선언 — 구성 `shape`·`attrs`, 보강(`enrichment`) provider, 노드 범위 `meta.*` 포함.
// 플러그인 스크립트에서 `/// <reference path="…/plugin-api.d.ts" />` 로 참조한다.
//
// 실행 환경: 호스트가 띄운 별도 프로세스의 QuickJS(ES2020+) — 모듈(import/require)·Node API·네트워크·파일·타이머 없음.
// 전역은 동결된 `mam` 하나뿐이다. 핸들러는 동기 함수여야 한다(Promise 를 돌려주면 호출이 실패한다).
// 한도(제안값): 힙 64 MiB, 스택 512 KiB, 호출당 CPU 2 s, 호출 1회 10 s, 호출당 메시지(host.call·log) 10,000,
// 워커 출력 줄 4 MiB, 소스 main.js 2 MiB. 10분 안에 결함 3회면 플러그인이 자동 비활성된다.

/** 호스트가 거절·실패시킬 때 `mam.host.call` 이 던지는 오류의 `code`. 메시지는 고정 문자열이며 입력을 되돌려주지 않는다 */
type MamHostErrorCode =
  | 'permission_denied' // 매니페스트에 선언하고 사용자가 허용한 권한이 아니거나 플러그인이 비활성 (비활성 플러그인의 `settings.get` 포함)
  | 'bad_request' // 알 수 없는 파라미터, 잘못된 id·키·태그 이름·limit·쿼리·언어 (`pluginId`·`meta.search` 의 `type` 같은 추가 필드 포함). `meta.search`·`meta.details` 는 보강(노드) 호출에 `assetId` 가 있거나 자산 호출에 없을 때도
  | 'unknown_method' // 아래 `MamHostMethods` 에 없는 메서드
  | 'not_found' // 자산이 없거나, 비활성이거나, 이 호출의 범위(선택·작업 자산) 밖 — 모두 같은 응답. `meta.details` 는 TMDB 에 없는 작품도 이 코드(메시지로 구분)
  | 'too_large' // KV 값 64 KiB 초과, 썸네일 1 MiB 초과
  | 'quota_exceeded' // KV 총량 256 MiB, 자산당 태그 100개, 호출당 새 태그 200개, 호출당 파생 데이터 32 MiB
  | 'unavailable' // 썸네일이 아직 없음, 메타 캐시 미스, 메타 조회 꺼짐(동의·키 없음) — 재시도 가능
  | 'busy' // DB 대기 마감 도달(재시도 가능)
  | 'internal' // 호스트 내부 오류 — 상세는 앱 로그에만 남는다
  | 'host_panic';

interface MamHostError extends Error {
  readonly code: MamHostErrorCode;
}

type MamAssetKind = 'image' | 'video' | 'audio';

// ---- 호스트 함수 ----------------------------------------------------------------------------

/** `asset.get` (권한 `asset.read.metadata`). 경로·태그·메모·내용 해시는 주지 않는다. 오프라인 자산도 반환(오류 아님) */
interface MamAssetInfo {
  assetId: number;
  mediaType: MamAssetKind;
  /** `superseded`·`deleted` 도 그대로 돌려준다 */
  status: 'active' | 'superseded' | 'deleted';
  availability: 'online' | 'offline';
  presence: 'present' | 'missing' | null;
  /** 마지막 경로 구성요소(제어문자 제거, 200자) */
  fileName: string | null;
  /** 촬영 시각(ms, epoch) */
  capturedAt: number | null;
  durationMs: number | null;
  width: number | null;
  height: number | null;
  /** 파일 크기(바이트). `asset.read.metadata` 만으로 항상 포함 */
  sizeBytes: number;
  /**
   * 관리 폴더 기준 상대 경로(`/` 구분, 파일 이름 포함). 드라이브 문자·UNC·볼륨 이름은 없다.
   * `asset.read.location` 권한이 허용된 경우에만 키가 있고(없으면 키 자체가 없다), 활성 위치가 관리 폴더 밖이면 `null` 이다 —
   * 플러그인이 `null` 을 처리해야 한다.
   */
  relPath?: string | null;
}

/** `asset.getDerived` (권한 `asset.read.derived`). v1 은 썸네일만 — 원본 파일은 열지 않는다 */
interface MamDerivedData {
  kind: 'thumbnail';
  size: 'small' | 'large';
  mime: 'image/webp';
  byteLength: number;
  dataBase64: string;
}

/** `asset.siblings` 결과 항목 — 같은 폴더의 직계 파일(자기 자신 포함). `assetId` 는 데이터일 뿐 `asset.get` 으로 열 수 없다(범위 밖이면 `not_found`) */
interface MamSiblingItem {
  assetId: number;
  fileName: string;
  sizeBytes: number;
  mediaType: MamAssetKind;
}

/** `asset.siblings` (권한 `asset.read.location`). 직계 2,000개·훑은 행 50,000개에 닿으면 `truncated: true` */
interface MamSiblingsResult {
  items: MamSiblingItem[];
  truncated: boolean;
}

/** `meta.tmdb` 후보 1건 — 호스트가 축소한 TMDB 검색 결과. 줄거리·포스터·출연은 주지 않는다 */
interface MamMetaCandidate {
  id: number;
  /** TMDB `media_type` — 노드 분류가 아니다. `meta.details` 와 `ref.type` 에 그대로 넘긴다(id 는 종류별 이름공간: `tv/1399` ≠ `movie/1399`) */
  type: 'tv' | 'movie';
  title: string;
  originalTitle: string;
  originalLanguage: string | null;
  year: number | null;
  originCountry: string[];
  voteCount: number;
  popularity: number;
}

type MamMetaLanguage = 'ko-KR' | 'en-US' | 'ja-JP' | 'de-DE' | 'es-ES' | 'fr-FR';

/** `meta.search`·`meta.details` 인자: 자산 범위(구성·메뉴 호출)는 `assetId` 필수, 노드 범위(보강 호출)는 `assetId` 금지 */
type MamMetaScope<P> = P | (P & { assetId: number });

interface MamHostMethods {
  'asset.get': { params: { assetId: number }; result: MamAssetInfo };
  'asset.getDerived': { params: { assetId: number; kind: 'thumbnail'; size?: 'small' | 'large' }; result: MamDerivedData };
  /** `asset.read.location`. 호출 범위 안의 자산이어야 한다(밖이면 `not_found`) */
  'asset.siblings': { params: { assetId: number }; result: MamSiblingsResult };
  /** KV 는 플러그인별 네임스페이스. `assetId` 를 생략하면 플러그인 전역 키. key 1~128자(제어문자 불가) */
  'kv.get': { params: { key: string; assetId?: number | null }; result: { found: false } | { found: true; value: unknown } };
  /** `kv.write`. 값은 JSON 직렬화 65,536 바이트 이하 */
  'kv.set': { params: { key: string; value: unknown; assetId?: number | null }; result: Record<string, never> };
  /** `kv.write`. 없는 키도 오류 아님 */
  'kv.delete': { params: { key: string; assetId?: number | null }; result: { deleted: boolean } };
  /** `kv.read`. 키 이름만 돌려준다. limit 기본 50, 1..=200. `nextCursor` 가 null 이면 끝 */
  'kv.list': {
    params: { assetId?: number | null; prefix?: string; cursor?: string; limit?: number };
    result: { keys: string[]; nextCursor: string | null };
  };
  /** `tag.write`. tags 1~20개, 이름 1~100자. 이미 붙은 태그는 건너뛴다. 제거 API 는 없다 */
  'tag.add': { params: { assetId: number; tags: string[] }; result: { added: number } };
  /**
   * 권한 `meta.tmdb`. **캐시만 읽는다** — 없으면 `unavailable` 을 던지고, 호스트가 뒤에서 받아 둔 뒤 이 자산(또는 보강 노드 작업)을 다시 처리한다.
   * 검색은 TMDB 전체 검색(`multi`) 하나라 종류를 고르지 않는다 — 결과 `type` 이 tv/movie 를 알려 주고 인물은 호스트가 걸러 20건 미만일 수 있다.
   * 호출 맥락별 params(맥락은 호스트가 정하고 params 는 믿지 않는다):
   *  - 보강(`enrichment`) provider 호출 = **노드 범위**: `{ query, language? }`. `assetId` 가 있으면 `bad_request`. 미스의 대기자는 이 호출의 노드 작업이다.
   *  - 구성·메뉴 호출 = **자산 범위**: `{ assetId, query, language? }`. `assetId` 는 이 호출 범위의 자산이어야 한다(밖이면 `not_found`, 없으면 `bad_request`). 라이브러리 그룹에 보이지 않는 자산은 호스트가 TMDB 요청을 만들지 않는다(계속 `unavailable`).
   * TMDB 로는 `query`(정규화)와 언어만 간다 — 경로·자산 id·연도는 가지 않는다. `query`: 1~100자, 제어문자·`/`·`\`·드라이브/UNC 형태·미디어 확장자 끝은 `bad_request`.
   * `language` 생략 = 앱 언어. 동의가 없거나 키가 없으면 `unavailable`(요청 0건). `stale: true` = 7일 지난 값(호스트가 새로 받는 중).
   */
  'meta.search': {
    params: MamMetaScope<{ query: string; language?: MamMetaLanguage }>;
    result: { status: 'hit'; stale: boolean; language: string; results: MamMetaCandidate[] };
  };
  /** 권한 `meta.tmdb`. 캐시만 읽는다(맥락별 `assetId` 규칙은 `meta.search` 와 같음). `type` 은 후보의 `type` 을 그대로 — 틀리면 TMDB 404 → `not_found`. `id` 1..=2^31-1 */
  'meta.details': {
    params: MamMetaScope<{ type: 'tv' | 'movie'; id: number; language?: MamMetaLanguage }>;
    result: {
      status: 'hit';
      stale: boolean;
      item: { id: number; type: 'tv' | 'movie'; title: string; originalTitle: string; year: number | null; seasons?: { season: number; episodeCount: number }[] };
    };
  };
  /**
   * 권한 불필요. 사용자 설정 파일(템플릿 기본값 위에 사용자 값을 덮은 최상위 객체). manifest `secrets` 항목은 들어 있지 않다.
   * 파일이 없거나 오류이면 템플릿 기본값. `settings` 를 선언하지 않은 플러그인은 `{ values: {}, revision: "" }`.
   * `revision` 은 값이 바뀔 때만 바뀐다 — 파생 표를 메모이즈할 때 쓴다. 설정 변경은 이미 처리한 자산에 자동 반영되지 않는다(사용자가 전체 다시 실행).
   * `ifRevision`(문자열, 64바이트 이하)이 현재 revision 과 같으면 값을 싣지 않고 `{ unchanged: true, revision }` 만 돌려준다 —
   * 자산마다 부르는 플러그인이 값 전체(최대 64 KiB)를 매번 복사·직렬화하지 않도록 마지막으로 받은 revision 을 넘긴다.
   * 그 밖의 params(알 수 없는 키, 문자열이 아닌 `ifRevision`)는 `bad_request`.
   */
  'settings.get': {
    params: { ifRevision?: string };
    result: { values: Record<string, unknown>; revision: string } | { unchanged: true; revision: string };
  };
  /**
   * 권한 불필요(활성 플러그인만). 이 플러그인에 `meta.tmdb` 가 **지금 허용돼 있는가** — `meta.tmdb` 는 권한 Dialog 가 아니라 사용자의 TMDB 동의로만 허용된다.
   * `granted: false` 이면 `meta.search`·`meta.details` 는 `permission_denied` 이고 구성 결과의 `ref` 키는 `output_invalid` 이므로, 이때는 `ref` 를 내지 말고 시리즈 트리만 반환한다.
   * 네트워크·DB 접근 없음(메모리 권한 조회). params 는 비어 있어야 한다(그 밖은 `bad_request`). 이 메서드가 없는 구 호스트는 `unknown_method` — `granted: false` 와 같게 처리한다.
   * 동의·허용이 바뀌면 호스트가 이 플러그인의 결과를 전체 다시 처리한다.
   * 보강(`enrichment`) provider 는 호스트가 원천 권한이 허용되고 플러그인이 켜져 있을 때만 부르므로 이 메서드를 부를 필요가 없다 — 새 플러그인은 쓰지 말 것(제거는 apiVersion 2 때).
   */
  'meta.status': { params: Record<string, never>; result: { granted: boolean } };
}

// ---- 진입점 ---------------------------------------------------------------------------------

/** 메뉴 명령 호출 인자 — 사용자가 선택한 자산 (중복 제거, 최대 10,000). 이 자산들만 `assetId` 로 접근할 수 있다 */
interface MamCommandParams {
  assetIds: number[];
}

/** 명령 반환값: 문자열이면 사용자에게 토스트로 보인다(제어문자 제거, 200자 절단). 그 밖의 값은 무시 */
type MamCommandResult = string | void | null | undefined;

/** `contributes.providers.metadata|analysis` 호출 인자 — 자산 1개, `revision` 은 처리 대상 자산 revision */
interface MamAutoProviderParams {
  assetId: number;
  kind: 'metadata' | 'analysis';
  revision: number;
}

/** `contributes.providers.export` 호출 인자 — 사용자가 고른 자산(1~5,000) */
interface MamExportProviderParams {
  assetIds: number[];
  kind: 'export';
}

/** `contributes.providers.structure` 호출 인자 — 자산 1개 */
interface MamStructureProviderParams {
  assetId: number;
  kind: 'structure';
  revision: number;
}

/** 구성 형태. 매니페스트 `structure[].shape` 로 선언한다(호스트 정의 닫힌 집합). `series`: 최대 2단(시리즈 › 시즌), `attrs` = 시즌 노드 `{ season }`·자산 `{ season, episode? }` */
type MamShape = 'series';
/** 보강 원천. 매니페스트 `enrichment[].source` 로 선언한다(호스트 정의 닫힌 집합). `tmdb` 는 권한 `meta.tmdb` + 비밀 `tmdbApiKey` 가 필요하다 */
type MamEnrichSource = 'tmdb';

/**
 * `contributes.providers.enrichment` 호출 인자 — 노드 1개. 자산·경로 접근 없음(호출 범위의 자산 0개: `asset.*` 는 `not_found`).
 * 호스트는 원천 권한이 허용되고(`meta.tmdb` = 동의) 플러그인이 켜져 있을 때만 부른다.
 */
interface MamEnrichmentProviderParams {
  kind: 'enrichment';
  shape: MamShape;
  /** 대상 구성의 1단 노드. 같은 key 는 같은 노드. title 은 구성 플러그인이 정한 표시 이름 */
  node: { key: string; title: string; depth: 1; attrs: Record<string, number | string> };
  /** 이 노드 작업의 revision (역전 방지용, 플러그인은 무시해도 된다) */
  revision: number;
}

type MamProviderParams = MamAutoProviderParams | MamExportProviderParams | MamStructureProviderParams | MamEnrichmentProviderParams;

/**
 * metadata/analysis provider 반환값. 호스트가 검증해 한 트랜잭션으로 기록한다(자산 단위 KV, 태그).
 * `kv` 는 최대 32개 항목(키·값 규칙은 `kv.set` 과 같음, `kv.write` 필요), `tags` 는 1~20개(`tag.write` 필요).
 * 그 밖의 필드·형식 오류는 작업 실패(output_invalid)다.
 */
interface MamAutoProviderOutput {
  kv?: Record<string, unknown>;
  tags?: string[];
}

/**
 * 보강 연결 — 원천별로 `source` 로 구분한다. 원천마다 type·id 형식이 다르다(호스트가 원천별로 검증).
 * `type` 은 노드 분류가 아니라 **플러그인이 고른 검색 결과의 `type`** 이다.
 */
type MamEnrichmentLink = {
  source: 'tmdb';
  type: 'tv' | 'movie';
  /** 1..=2^31-1 */
  id: number;
  /** true = 확인 필요(포스터·상세를 받지 않는다) */
  review?: boolean;
};

/**
 * 보강 provider 반환값:
 *  - `null`·`undefined`·`{}`(link 키 없음): 판단 보류 — 이전 연결을 유지한다(캐시 미스(`unavailable`)면 이렇게 반환 → 호스트가 받은 뒤 다시 호출)
 *  - `{ link: null }`: "연결 없음"으로 판단
 *  - `{ link: {...} }`: 연결. 사용자가 고정한 연결은 어느 경우에도 바뀌지 않는다
 *  - `seasons: false`: 이 연결의 시즌(회차 목록) 조회를 만들지 않는다(기본 true)
 * 그 밖의 필드·형식 오류, `source` 가 매니페스트의 source 와 다름 → 작업 실패(output_invalid)
 */
type MamEnrichmentResult = { link?: MamEnrichmentLink | null; seasons?: boolean } | null | void | undefined;

/**
 * 구성 `ref`(apiVersion 1 호환, 3.x 사본) — `meta.tmdb` 가 허용된 구성 provider 만 쓸 수 있다(없으면 `output_invalid`).
 * 필드 생략 = 이전 연결 유지, `null` = "연결 없음"으로 판단(사용자가 고정한 연결은 어느 쪽으로도 바뀌지 않는다).
 * @deprecated 새 플러그인은 구성에 `shape`·`attrs` 를, 보강은 `enrichment` provider 를 쓴다. 연결 우선순위: 사용자 고정 > 보강 > 구성 `ref`.
 */
type MamTmdbWorkRef = {
  source: 'tmdb';
  type: 'tv' | 'movie';
  /** 1..=2^31-1 */
  id: number;
  /** true = 확인 필요(포스터를 받지 않는다) */
  review?: boolean;
};
/** @deprecated `attrs`(`MamSeriesSeasonAttrs`)를 쓴다. 2단 노드의 시즌 번호(0..=1000). 같은 노드의 `path[0].ref.type` 이 `movie` 이면 함께 쓸 수 없다(`output_invalid`) */
type MamTmdbSeasonRef = { source: 'tmdb'; season: number };
/** @deprecated `attrs`(`MamSeriesEpisodeAttrs`)를 쓴다. 이 자산의 시즌·회차 번호(이름에서 뽑은 값). `episode` 0..=10000 */
type MamTmdbEpisodeRef = { source: 'tmdb'; season: number; episode?: number };

/**
 * 구성 `attrs` — 매니페스트가 `shape` 를 선언한 structure provider 전용, **권한 불필요**(`meta.tmdb` 와 무관하게 저장된다).
 * shape `series`: `path[1]`(시즌 노드)에만 `{ season }`, 자산(회차)에 `{ season, episode? }`.
 * 위치별 의미 — `path[1].attrs`: 생략 = 저장값 유지(같은 노드를 여러 자산이 공유), `null` = 시즌 번호 삭제, 객체 = upsert.
 * 최상위 `attrs`: 생략·`null` = 이 자산의 회차 행 삭제, 객체 = upsert.
 * 검증 실패(`output_invalid`): `shape` 미선언 provider 의 `attrs`, 위치 위반(`path[0]`·`path[2..]`), 모르는 키·범위 밖 값, 같은 위치에 `attrs` 와 `ref` 를 함께 냄.
 */
type MamSeriesSeasonAttrs = { season: number }; // 0..=1000
type MamSeriesEpisodeAttrs = { season: number; episode?: number }; // season 0..=1000, episode 0..=10000

/** 구성 노드 하나 — `key` 가 같으면 같은 노드(관리 폴더를 가로질러 합쳐진다) */
interface MamStructureNode {
  /** 앞뒤 공백 제거 후 1~128자, 제어문자 불가 */
  key: string;
  /** 표시 이름. 1~200자. `meta.tmdb` 로 받은 텍스트(제목·줄거리 등)를 넣지 말 것 — 표시는 호스트가 따로 한다(TMDB 약관: ML·AI 입력 금지 데이터와 분리) */
  title: string;
  /** 형제 정렬 키 — 문자열(≤ 64자) 또는 정수 0..=999,999,999 (실수·음수 불가) */
  sort?: string | number;
  /** 시즌 노드(`path[1]`)에만, shape `series` 선언 provider 만. 같은 `key` 의 노드는 모든 자산이 같은 값을 주는 것이 좋다 */
  attrs?: MamSeriesSeasonAttrs | null;
  /**
   * @deprecated apiVersion 1 호환(3.x 사본). 새 플러그인은 `attrs` + 보강 provider 를 쓴다. `attrs` 와 같은 위치에 함께 낼 수 없다.
   * `path[0]` 은 `MamTmdbWorkRef | null`, `path[1]` 은 `MamTmdbSeasonRef | null`, 그 밖의 위치는 불가.
   * **`ref` 는 노드 입력(1단 `key`·`title`)과 호스트 캐시만으로 정해야 한다 — 파일 연도·회차/제목 경로·시즌 유무·폴더 같은 자산마다 다른 신호를 쓰지 말 것.**
   * 같은 `key` 의 노드에 모든 자산이 같은 값을 줘야 하고, 자산마다 다르면 처리 순서에 따라 연결이 바뀐다(호스트는 마지막에 쓴 값을 남긴다).
   */
  ref?: MamTmdbWorkRef | MamTmdbSeasonRef | null;
}

/**
 * structure provider 반환값. `null` = 이 구성에 속하지 않음. `path` 길이는 1..=`maxDepth`.
 * `sort`(자산): 문자열 ≤ 64자 또는 정수 0..=999,999,999 — 숫자는 호스트가 10자리 0 채움 문자열로 저장하므로
 * 문자열 정렬과 섞여도 숫자 순서가 유지된다. 그 밖의 필드·형식 오류는 작업 실패(output_invalid)다.
 * `sort` 는 **자기 노드 안**의 순서다(노드 간 순서는 노드의 `sort`·제목). 같은 `sort` 의 자산은 같은 항목의 중복으로 본다 —
 * manifest `minMembers` 는 파일 수가 아니라 1단 노드 하위의 **서로 다른 `sort` 값 수**로 판정한다(빈 `sort` 는 각각 다른 값으로 센다).
 */
type MamStructureResult = {
  path: MamStructureNode[];
  sort?: string | number;
  /** 자산 표시 이름(예: 에피소드 제목). ≤ 200자 */
  label?: string;
  /** 0.0..=1.0, 기본 1.0. `minConfidence` 미만이면 "확인 필요" 로 분류된다 */
  confidence?: number;
  /** 이 자산의 시즌·회차(이름에서 뽑은 값, 권한 불필요, shape `series` 선언 provider 만). 생략·`null` = 없음(이 자산의 회차 행 삭제) */
  attrs?: MamSeriesEpisodeAttrs | null;
  /** @deprecated `attrs` 를 쓴다. 이 자산의 시즌·회차(`meta.tmdb` 필요). 생략·`null` = 없음(이전 값 삭제). `attrs` 와 함께 낼 수 없다 */
  ref?: MamTmdbEpisodeRef | null;
} | null;

/** export provider 반환값 — `text` 와 `dataBase64` 중 정확히 하나. 디코딩 후 3 MiB − 4 KiB 이하, 자산 5,000개 이하 */
type MamExportProviderOutput = { text: string } | { dataBase64: string };

type MamProviderResult = MamAutoProviderOutput | MamExportProviderOutput | MamStructureResult | MamEnrichmentResult | null | void | undefined;

interface MamLog {
  /** `debug` 는 디버그 로깅일 때만 남는다. 4,096 바이트 초과는 잘림, 제어문자·비밀 형태 문자열은 마스킹, 초당 20건 제한 */
  debug(...args: unknown[]): void;
  info(...args: unknown[]): void;
  warn(...args: unknown[]): void;
  error(...args: unknown[]): void;
}

interface Mam {
  readonly host: {
    /** 호스트 함수를 동기 호출한다. 실패하면 `MamHostError` 를 던진다 */
    call<M extends keyof MamHostMethods>(method: M, params: MamHostMethods[M]['params']): MamHostMethods[M]['result'];
  };
  readonly commands: {
    /** id 는 plugin.json `contributes.commands[].id` 와 같아야 호출된다. 중복 등록은 오류 */
    register(id: string, handler: (params: MamCommandParams) => MamCommandResult): void;
  };
  readonly providers: {
    /** id 는 plugin.json 의 provider id. `params.kind` 로 종류를 구분한다 */
    register(id: string, handler: (params: MamProviderParams) => MamProviderResult): void;
  };
  readonly log: MamLog;
}

declare const mam: Mam;
