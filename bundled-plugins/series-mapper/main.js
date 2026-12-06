/// <reference path="./plugin-api.d.ts" />
// @ts-check
// series-mapper 3.0.0 — 파일명·폴더명만 보고 시리즈 구성(`series` 하나)을 만든다. TV·영화를 구분하지 않는다: 회차가 있으면 시리즈 > (시즌), 없으면 제목 1단. 원본 파일을 읽지 않는다.
// 선택 기능: TMDB 동의(설정 > 플러그인)와 API 키가 있으면 1단 노드(시리즈·영화 제목)를 TMDB 작품에 연결한다(`ref`). 호스트가 요청·캐시·키·동의를 맡고, 이 플러그인은 `meta.search` 로 **캐시만** 읽는다.
// 동의 전·구 호스트에서는 `meta.status` 가 허용 안 됨으로 답하므로 `ref` 키를 하나도 내지 않는다 — 출력이 TMDB 없는 2.0.1 과 같다(트리는 항상 만든다). 미스(`unavailable`)는 던지지 않고 `ref` 를 생략해 정상 반환한다.
// File/folder-name heuristics only: ONE structure provider (`series`), no TV/movie split — episodes become series > (season), everything else a one-level title node. Never opens the file.
// Optional TMDB linking (`ref`) runs only when `meta.status` says granted; otherwise NO `ref` key is emitted and the output equals 2.0.1. Node keys/titles come from the parser only — never from TMDB text.
//
// 구성: ① RULES (사용자가 고치는 유일한 구역) ② 판단 함수(순수 — 코퍼스가 직접 검증) ③ TMDB 연결 판단 ④ provider 진입점.
// Layout: (1) RULES — the only block users edit, (2) pure parsing functions, (3) TMDB link decision, (4) provider registration.
// 모듈·타이머·Node API 가 없는 단일 파일 QuickJS 환경이라 한 파일로 둔다 (import 불가). Single file by necessity (no modules in the sandbox).

// =====================================================================================================
// ① RULES — 이 구역만 고쳐도 동작이 바뀐다 / Editing only this block changes behaviour
// =====================================================================================================
const RULES = {
  // 회차 패턴. 위에서부터 먼저 맞는 것 하나만 쓴다. 정규식은 `g` 플래그 없이, 이름 있는 그룹을 쓴다:
  //   season(시즌 번호), eps(회차 숫자들 — 첫 숫자가 정렬 기준, 마지막은 범위 표시), date(방송일 YYMMDD|YYYYMMDD)
  // 검사 대상 문장은 `.`·`_` 가 공백으로 바뀌고 [괄호]·(괄호)·해상도 같은 잡음이 지워진 상태다.
  // Episode patterns, first match wins. Named groups: season, eps (first = sort key, last = range end), date.
  // `conf` = RULES.confidence 키. 제목이 파일 이름에 없으면 폴더 이름에서 가져온다.
  episode: [
    // Show.S01E03 · Show S02 EP05 · S01E01E02 · S01E01-E02 · S01E01-02 (다회차: 첫 회차로 정렬, 라벨에 범위) · S00E01(스페셜)
    { name: 'sxxeyy', conf: 'pattern', re: /(?<![0-9A-Za-z])S(?<season>\d{1,2})[ -]?EP?(?<eps>\d{1,4}(?:-?E\d{1,4}|-\d{1,4}(?![\dpPiIkK]))*)/i },
    // Show Season 1 Episode 3
    { name: 'words', conf: 'pattern', re: /(?<![0-9A-Za-z])Season ?(?<season>\d{1,2}) ?Episode ?(?<eps>\d{1,4})/i },
    // Show 1x03 (1920x1080 같은 해상도는 앞뒤 경계 검사로 제외)
    { name: 'nxmm', conf: 'pattern', re: /(?<![0-9A-Za-z])(?<season>\d{1,2})x(?<eps>\d{2,3})(?![0-9A-Za-z])/i },
    // 프로그램 시즌2 03화 · 시즌 2 제3회
    { name: 'koSeasonEp', conf: 'pattern', re: /시즌 ?(?<season>\d{1,2}) ?(?:제 ?)?(?<eps>\d{1,4}) ?[화회]/ },
    // 프로그램.E123.240101 — 방송 회차 + 날짜 (정렬은 회차, 날짜는 라벨)
    { name: 'broadcast', conf: 'pattern', re: /(?<![0-9A-Za-z])EP? ?(?<eps>\d{1,4}) (?<date>(?:20\d{2}|\d{2})(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))(?![0-9])/i },
    // 프로그램.060506.e001 — 날짜가 회차 앞 (정렬은 회차, 날짜는 라벨). "제1회 …" 같은 부제의 회차보다 먼저 본다
    { name: 'broadcastDateFirst', conf: 'pattern', re: /(?<![0-9])(?<date>(?:20\d{2}|\d{2})(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])) EP? ?(?<eps>\d{1,4})(?![0-9A-Za-z])/i },
    // 1-2회 합본 · 3~4화 (범위: 첫 회차로 정렬, 라벨에 범위)
    { name: 'koRange', conf: 'pattern', re: /(?<![0-9])(?<eps>\d{1,4}-\d{1,4}) ?[화회](?![가-힣])/ },
    // 3화 · 제3회 · 03회 (뒤가 한글로 이어지면 "3회사" 같은 낱말로 보고 제외)
    { name: 'koEp', conf: 'pattern', re: /(?<![0-9])(?:제 ?)?(?<eps>\d{1,4}) ?[화회](?![가-힣])/ },
    // Show E03 · EP03 (시즌 없음 → 시즌 노드 없이 시리즈 바로 아래)
    { name: 'epOnly', conf: 'pattern', re: /(?<![0-9A-Za-z])EP?(?<eps>\d{1,4})(?![0-9A-Za-z])/i },
    // 애니 스타일 "Show - 03"
    // noYear: 이름에 연도가 있으면 건너뜀 (영화 "Title (2023) - 2" 가 회차로 읽히지 않게)
    { name: 'dashNumber', conf: 'dashNumber', re: /(?<=\S) - (?<eps>\d{1,3})(?![0-9A-Za-z])/, noYear: true },
    // 프로그램 240102 · 프로그램 20240102 — 날짜만 있는 방송 (정렬은 날짜 YYYYMMDD)
    { name: 'dateOnly', conf: 'date', re: /(?<![0-9])(?<date>(?:20\d{2}|\d{2})(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))(?![0-9])/ },
    // 발리에서_생긴일_01부 · 제3부 — "N부" 회차 (뒤가 한글이면 "20부작" 같은 낱말로 보고 제외). 날짜가 있는 이름은 위 dateOnly 가 먼저 잡아 날짜 정렬을 유지한다
    { name: 'koPart', conf: 'pattern', re: /(?<![0-9])(?:제 ?)?(?<eps>\d{1,4}) ?부(?![가-힣])/ },
  ],

  // 제목 끝에서 지울 꼬리: 합본·회차 범위 / Trailing tags stripped from a title: compilation ("합본") and episode ranges
  titleStrip: [
    /\s*\d{1,3}\s?[-~]\s?\d{1,3}\s?(?:[회화부]\s*)?(?:합본|통합본|몰아보기)$/, // 1-2회 합본
    /\s*\d{1,3}\s?[-~]\s?\d{1,3}\s?[회화부]$/, //                                1-2회
    /\s*(?:합본|통합본|몰아보기)$/, //                                            합본
    /\s+(?:최종|최종회|완결|마지막)$/, //                                          열혈사제2.최종.E12
  ],
  // 제목 끝의 방송 날짜("예능 060506 e001" 처럼 날짜가 회차 앞). 그룹 `date` — 제목에서 빼고 라벨 날짜로 쓴다.
  // Trailing broadcast date in a title (date before the episode token): removed from the title, kept as the label date.
  titleDate: /\s(?<date>(?:20\d{2}|\d{2})(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))$/,

  // "드라마/드라마 01.mp4" 처럼 접두 + 번호 이름에서 번호 뒤에 와도 되는 꼬리 표시 / tags allowed after the number in "Title 01 <tag>" files
  trailTag: [/\s+(?:자체 ?자막|한글 ?자막|완결|완결편|무삭제|수정본|재업|고화질|본편|final)$/i],

  // 방송 클립(유튜브식): "[클립 제목] … [프로그램명 시즌4_English Name] _ KBS 220814 방송". 끝이 "_ 채널 날짜 방송" 이면
  // 그 앞 마지막 [...] 의 `_` 앞(한글 부분)이 시리즈, 클립 제목은 라벨, 날짜는 정렬. 그룹 `date`. 채널 목록은 여기서 고친다.
  // YouTube-style clips: tail "_ CHANNEL yymmdd 방송" → program = last [...] before it (text before `_`), label = clip title. Edit the channel list here.
  clipTail: /\s*[_|｜]\s*(?:KBS ?[12]?|MBC|SBS|JTBC|tvN|TV조선|채널 ?A|MBN|EBS ?[12]?|ENA|OCN|Mnet|iHQ)\s*(?<date>(?:20\d{2}|\d{2})(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))\s*(?:본?방송|재방송)?$/i,
  clipProgramSep: '_', //                                                   프로그램명 | 영문명 구분 / separator between program and English name
  titleSeason: /^(?<title>.*\S)\s+(?:시즌|season) ?(?<n>\d{1,2})$/i, // 제목 끝 "시즌4" → 시즌 4 (방송 클립 프로그램명·파일 제목)

  // 시즌 폴더 이름. 이름 있는 그룹 `n`(시즌 번호) 필수, `title`(폴더에 제목이 같이 있을 때) 선택.
  // Season folder names. Required group `n`; optional group `title` when the folder also carries the series title.
  seasonFolder: [
    /^(?:season|시즌)[ ._-]?(?<n>\d{1,2})$/i, // Season 01, 시즌 2
    /^S(?<n>\d{1,2})$/i, //                      S01
    /^(?<n>\d{1,2})기$/, //                      2기
    /^(?<title>.+?)[ ._-]+(?:season|시즌)[ ._-]?(?<n>\d{1,2})$/i, // Breaking Bad Season 1
  ],
  // 스페셜 폴더 → 시즌 0 / Specials folders → season 0
  specialFolder: [/^(?:specials?|스페셜|특별편|특집)$/i],
  // 스페셜 폴더 안 파일 이름의 제목 끝에 붙은 같은 낱말은 제목에서 뺀다 ("겨울 항구 스페셜 01화" → "겨울 항구")
  // Same words at the end of a file title inside a Specials folder are dropped from the title.
  specialSuffix: [/\s+(?:specials?|스페셜|특별편|특집)$/i],

  // 잡음 토큰(대소문자 무시, 첫 낱말은 제외). 제목에서 빠지고, 영화는 이 토큰부터 뒤를 버린다.
  // Noise words (case-insensitive, never the first word). Removed from titles; movies are cut at the first one.
  noise: [
    '1080p', '720p', '480p', '2160p', '4k', 'uhd', 'fhd', 'hd', 'x264', 'x265', 'h264', 'h265', 'hevc', 'avc',
    'web-dl', 'webdl', 'webrip', 'web', 'bluray', 'bdrip', 'brrip', 'dvdrip', 'hdtv', 'hdrip', 'remux',
    'next', '한글자막', '자막', 'korsub', 'kor', 'eng', 'dual', 'multi', 'subbed',
    'repack', 'proper', 'uncut', 'extended', 'internal', 'amzn', 'nf', 'dsnp', 'atvp', 'hmax',
    'ddp', 'aac', 'ac3', 'dts', 'hdr', 'hdr10', 'sdr', '10bit', 'onair',
    'remastered', 'unrated', 'theatrical', 'imax', 'criterion', 'dubbed',
  ],
  // 정규식 잡음(`g` 필수): 해상도·코덱(뒤에 붙은 -릴리스그룹 포함)·오디오 채널·비트심도
  // Regex noise (must have `g`): resolution, codec (+ trailing -group), audio channels, bit depth.
  noisePattern: [
    /(?<![A-Za-z0-9])\d{3,4}x\d{3,4}(?![A-Za-z0-9])/gi, // 1920x1080
    /(?<![A-Za-z0-9])\d{3,4}[pi](?![A-Za-z0-9])(?:-[A-Za-z0-9]+)?/gi,
    /(?<![A-Za-z0-9])[hx]\.?26[45](?![A-Za-z0-9])(?:-[A-Za-z0-9]+)?/gi,
    /(?<![A-Za-z0-9])(?:DDP?|AAC|AC3|DTS|FLAC|EAC3|TrueHD|Atmos)[ .]?\d(?:\.\d)?(?![A-Za-z0-9])/gi,
    /(?<![A-Za-z0-9])\d{1,2}bit(?![A-Za-z0-9])/gi,
    // 오디오 채널 배치(5.1·2.0·7.1·6CH) — " - 2.0" 이 회차로 읽히지 않게 / audio channel layouts must never read as episodes
    /(?<![A-Za-z0-9])[1-9]\.[01](?![A-Za-z0-9])/g,
    /(?<![A-Za-z0-9])\d{1,2}ch(?![A-Za-z0-9])/gi,
  ],
  // 영화 분할 파일 표시(CD1·Disc 2·DVD1·"_1"/"_2") — 제목·속편 판정 전에 지워 같은 영화로 묶는다(`g` 필수).
  // `Part 1`/`Part 2` 는 속편 표시이므로 여기 두지 않는다. / Split-file markers removed before movie keys (`g` required); "Part 2" stays a sequel marker.
  splitPart: [/(?<![A-Za-z0-9])(?:CD|Disc|Disk|DVD)[ ._-]?\d{1,2}(?![A-Za-z0-9])/gi, /(?<=[^\s_])_[1-9]$/g],

  // 이름 속 ID 태그 → TV 시리즈 key 가 `tmdb:123` 형태가 된다 (같은 ID = 같은 시리즈). 그룹 1=종류, 2=값.
  // 영화는 ID 가 작품마다 달라 속편이 묶이지 않으므로 key 로 쓰지 않는다(제목만 지움).
  // ID tags → TV key like `tmdb:123`. Not used for movies (IDs are per film, so sequels would never group).
  idTag: [/[[({](tmdb|imdb|tvdb)(?:id)?[-=](tt\d+|\d+)[\])}]/i],

  // 이 폴더 이름(경로 어느 단계든)이면 구성 밖(null) — 부가 영상 / Any path folder matching → outside (null)
  extraFolder: [
    /^(?:extras?|featurettes?|bonus|trailers?|samples?|behind the scenes|deleted scenes|interviews?|scenes)$/i,
    /^(?:부가영상|부가 영상|예고편|메이킹|삭제 ?장면|특전)$/,
  ],
  // 제목 후보로 쓰지 않을 일반 폴더 이름 / Folder names never used as a title
  genericFolder: [/^(?:tv|tv shows?|series|dramas?|videos?|movies?|films?|downloads?|영화|드라마|예능|시리즈|다운로드|동영상)$/i],
  // 샘플: 같은 폴더 최대 영상의 maxShare 이하이면서 maxBytes 미만이면 구성 밖 / Sample-size rule: ≤ share of largest sibling AND < bytes
  sample: { maxShare: 0.05, maxBytes: 200 * 1024 * 1024 },
  // 파일 이름(확장자 제외)이 맞으면 구성 밖(null): 샘플·예고편·티저, 카메라/화면 녹화 파일
  // File stem matches → outside (null): samples, trailers, teasers, camera / screen-recording clips.
  exclude: [
    /(?<![A-Za-z])(?:sample|trailer|teaser)(?![A-Za-z])/i,
    /예고(?:편)?(?![가-힣])|티저/,
    /^(?:VID|MOV|MVI|PXL|DJI|IMG|GOPR?|GX|DSC|WIN|PXL|Screen ?Recording|Screenshot)[ _-]?\d/i,
    /^(?:20\d{6}|\d{8})[ _-]\d{6}/,
    /^(?:화면 ?녹화|녹화|스크린 ?샷)[ _-]?\d/,
  ],
  // 영화 파일 이름이 이런 일반 이름이면 폴더 이름을 제목으로 쓴다 / Generic movie file names → use the folder name
  genericName: [/^(?:movie|video|film|main|feature|title|disc|cd)[ _-]?\d*$/i, /^(?:영화|본편)[ _-]?\d*$/],
  // 연도가 없고 숫자뿐인 이름(날짜·카운터·번호)은 영화로 보지 않는다. 1917·2012 같은 연도 꼴은 영화 제목으로 인정.
  // Digits-only names without a year (dates, counters, track numbers) are not movies; year-like titles such as 1917 are.
  notMovie: [/^(?!(?:19|20)\d{2}$)\d+$/],

  // 영화 속편 표시(끝에서 제거, 그룹 1 = 숫자 또는 로마 숫자). 제거한 제목이 key, 번호가 정렬 키.
  // Sequel markers stripped from the end of a movie title (group 1 = digit or roman numeral).
  // 마지막 두 개: 부제가 붙은 속편("Starfall 2 - Rising") — 번호 뒤를 모두 뗀다.
  sequel: [/\sPart\s?(\d)$/i, /\s(\d)$/, /\s(II|III|IV|V)$/i, /\s(\d)편$/, /(?<=[가-힣])(\d)$/, /\s(\d)\s*[-:]\s+\S.*$/, /\s(II|III|IV)\s*[-:]\s+\S.*$/i],

  // 제목 통합 표: 표기 변형(정규화 key 비교) → 표시 제목. 시리즈 제목과 영화 제목(속편 표시 포함/제거 양쪽)에 적용.
  // 다른 제목의 속편("Aliens")은 여기서 "에이리언 2" 처럼 묶는다. 예시이므로 마음대로 고치거나 지워도 된다.
  // Title alias table: spelling variant (compared by normalized key) → canonical display title. Examples — edit freely.
  aliases: {
    '브레이킹배드': '브레이킹 배드',
    'breaking bad': '브레이킹 배드',
    'alien': '에이리언',
    'aliens': '에이리언 2',
    'alien 3': '에이리언 3',
  },

  // 판단 근거별 신뢰도(0~1). 호스트 minConfidence(0.6) 미만이면 "확인 필요" 로 간다. 최종값 = 회차 근거와 제목 근거 중 낮은 쪽.
  // Confidence per evidence; below the provider's minConfidence (0.6) lands in "needs review". Final = min(episode, title).
  confidence: {
    pattern: 0.9, //      SxxEyy·n화 같은 명확한 회차 패턴 또는 파일 이름 속 제목 / explicit pattern or title from the file name
    dashNumber: 0.7, //   "Show - 03"
    date: 0.8, //         날짜만 있는 방송 / date-only broadcast
    folderTitle: 0.8, //  제목을 폴더 이름에서 가져옴 / title taken from a folder
    clip: 0.8, //         방송 클립 이름 "… _ KBS 220814 방송" / broadcast-clip name
    prefixFolder: 0.7, // "드라마/드라마 01.mp4": 접두 = 폴더 이름, 번호 형제 3개 이상 / prefix = folder, ≥3 numbered siblings
    numberedFolder: 0.7, // "폴더/01.제목·02 제목": 번호 + 제목 형제 3개 이상 → 시리즈 = 폴더 이름 (R1) / ≥3 "NN title" siblings → series = folder (R1)
    prefixSiblings: 0.5, // 접두가 폴더와 다르지만 0 채운 번호 형제 3개 이상 / shared prefix, padded numbers, folder differs
    bareNumber: 0.5, //   "03.mkv" 처럼 번호만 있음 / bare number
    byOrder: 0.4, //      번호가 전혀 없어 이름 순서로 배정 / ordered by name only
    movieYear: 0.9, //    영화: 제목 + 연도 / movie with year
    movieNoYear: 0.75, // 영화: 연도 없음 / no year
    movieShort: 0.5, //   영화: 제목이 한 글자 / one-character title
  },

  // 노드 표시 이름 (`{n}` = 시즌 번호) / Node display strings
  text: { season: '시즌 {n}', special: '스페셜' },

  // 한도: 형제 검사 상한(호출당 CPU 보호), 다회차 범위 상한, 이름 순서 배정 상한, 연도 허용 범위
  // Limits: siblings scanned (CPU), max multi-episode span, byOrder sibling cap, accepted year range.
  // byOrderMaxSiblings 는 maxSiblingsScanned 보다 작아야 한다(잘린 목록으로 순서를 배정하지 않기 위해). 호출당 CPU 한도(2초) 때문에 상한을 낮게 둔다.
  limits: { maxSiblingsScanned: 200, maxMultiSpan: 10, byOrderMaxSiblings: 100, minYear: 1900, maxYear: 2035 },
};

// =====================================================================================================
// ② 판단 함수 (순수) / Pure parsing functions
// =====================================================================================================

/**
 * @typedef {{ fileName?: string | null, relPath?: string | null, sizeBytes?: number | null, mediaType?: string }} FileInfo
 * @typedef {{ fileName: string, sizeBytes?: number | null, mediaType?: string }} SiblingInfo
 * @typedef {SiblingInfo[] | { items?: SiblingInfo[], truncated?: boolean } | null | undefined} SiblingsInput
 * @typedef {{ season: number, title: string | null }} SeasonInfo
 * @typedef {{ rule: (typeof RULES.episode)[number], index: number, end: number, season: number | null, ep: number | null, epLast: number | null, date: number | null }} EpisodeMatch
 * @typedef {{ kind: 'none' | 'excluded' | 'unresolved' } | { kind: 'episode', series: string, id: string | null, titleSrc: 'file' | 'folder', season: number | null, ep: number | null, epLast: number | null, date: number | null, epConf: string, suffix: string }} Analysis
 */

// 제어 문자 + 보이지 않는 서식 문자(U+200B–200F, 2028–202E, 2060–206F, FEFF) / control and invisible formatting characters
const CONTROL_RE = new RegExp(
  '[\\x00-\\x1f\\x7f-\\x9f' + [[0x200b, 0x200f], [0x2028, 0x202e], [0x2060, 0x206f], [0xfeff, 0xfeff]].map(([a, b]) => String.fromCharCode(a) + '-' + String.fromCharCode(b)).join('') + ']',
  'g',
);
const BRACKET_RE = /\[[^\]]*\]|\([^)]*\)|（[^）]*）|【[^】]*】/g;
const YEAR_BRACKET_RE = /[[(（]((?:19|20)\d{2})[\])）]/g;
const DATE_DOTTED_RE = /(?<![0-9])(20\d{2})[._-](0[1-9]|1[0-2])[._-](0[1-9]|[12]\d|3[01])(?![0-9])/g;
const SEP_EDGE_RE = /^[\s\-–—:~·|,]+|[\s\-–—:~·|,]+$/g;
// 가나·한자·한글 음절 범위(U+3040–30FF, 3400–9FFF, AC00–D7AF) / kana, CJK ideographs, Hangul syllables
const CJK_RE = /[぀-ヿ㐀-鿿가-힯]/;
const ROMAN = /** @type {Record<string, number>} */ ({ II: 2, III: 3, IV: 4, V: 5 });

/** @type {Set<string> | null} */
let noiseSet = null;
/** @type {Map<string, string> | null} */
let aliasMap = null;

// 사용자 설정(settings.json) — 호스트의 `settings.get` 값. `revision` 이 바뀔 때만 다시 만든다.
// User settings from `settings.get`; derived tables are rebuilt only when `revision` changes.
const SETTINGS_LIMITS = { aliases: 1000, aliasChars: 200, items: 200, itemChars: 64 };
/** @type {string | null} 마지막으로 반영한 revision (null = 아직 없음) */
let settingsRevision = null;
/** @type {Map<string, string>} 정규화 key → 표시 제목 (기본 표보다 우선) */
let userAliases = new Map();
/** @type {Set<string>} */
let userNoise = new Set();
/** @type {Set<string>} */
let userGenericFolders = new Set();

/** NFC 정규화한 문자열(문자열이 아니면 빈 문자열) / NFC string or '' */
function str(/** @type {unknown} */ v) {
  return typeof v === 'string' ? v.normalize('NFC') : '';
}

/** 제어·서식 문자 제거 + 공백 정리 / strip control chars, collapse whitespace */
function sanitize(/** @type {string} */ s) {
  return s.replace(CONTROL_RE, ' ').replace(/\s+/g, ' ').trim();
}

/** 코드포인트 단위 절단(서로게이트 쌍을 자르지 않는다) / truncate by code points */
function truncate(/** @type {string} */ s, /** @type {number} */ max) {
  const cp = Array.from(s);
  return cp.length <= max ? s : cp.slice(0, max).join('').trim();
}

/** key = NFC + 소문자 + 문자·숫자만 (한글을 지우지 않는다), 128자 상한 / lowercase letters+digits only (never strips Hangul) */
function makeKey(/** @type {string} */ title) {
  return truncate(str(title).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ''), 128);
}

/** 너무 짧은 제목: 비었거나 한 글자짜리 라틴 문자/숫자 / empty or a single non-CJK character */
function tooShort(/** @type {string} */ title) {
  const k = Array.from(makeKey(title));
  return k.length === 0 || (k.length === 1 && !CJK_RE.test(k[0]));
}

function stripExt(/** @type {string} */ name) {
  return name.replace(/\.[A-Za-z0-9]{1,5}$/, '');
}

function isNoiseToken(/** @type {string} */ t) {
  if (!noiseSet) noiseSet = new Set([...RULES.noise.map((n) => n.toLowerCase()), ...userNoise]);
  const k = t.replace(/^-+|-+$/g, '').toLowerCase();
  return k !== '' && noiseSet.has(k);
}

/** 제목으로 쓰지 않을 일반 폴더 이름인가(기본 규칙 + 사용자 설정의 정확히 같은 이름) / generic folder name (rules + user list) */
function isGenericFolder(/** @type {string} */ name) {
  const t = name.trim();
  return RULES.genericFolder.some((re) => re.test(t)) || userGenericFolders.has(t.toLowerCase());
}

/**
 * 이름 한 덩어리를 정리한다: ID 태그·괄호 연도 추출 후 괄호/잡음 제거, `.`·`_` → 공백.
 * Scrub one name: pull ID tag and bracketed year, drop brackets and regex noise, turn `.`/`_` into spaces.
 * @returns {{ text: string, pre: string, year: number | null, id: string | null }}
 */
function scrub(/** @type {string} */ stem) {
  let s = str(stem);
  /** @type {string | null} */
  let id = null;
  for (const re of RULES.idTag) {
    const m = re.exec(s);
    if (m) {
      if (!id) id = `${m[1].toLowerCase()}:${m[2].toLowerCase()}`;
      s = s.replace(m[0], ' ');
    }
  }
  const ys = [...s.matchAll(YEAR_BRACKET_RE)];
  const year = ys.length > 0 ? Number(ys[ys.length - 1][1]) : null;
  s = s.replace(BRACKET_RE, ' ').replace(DATE_DOTTED_RE, '$1$2$3');
  for (const re of RULES.noisePattern) s = s.replace(re, ' ');
  const pre = s.replace(/\s+/g, ' ').trim();
  const text = s.replace(/[._]+/g, ' ').replace(/\s+/g, ' ').trim();
  return { text, pre, year, id };
}

/** 잡음 낱말·가장자리 구분자·끝 연도를 정리한 제목 / title with noise words, edge separators and trailing year removed */
function cleanTitle(/** @type {string} */ text) {
  const kept = text.split(' ').filter((t, i) => t !== '' && (i === 0 || !isNoiseToken(t)));
  let s = kept.join(' ').replace(SEP_EDGE_RE, '');
  for (const re of RULES.titleStrip) s = s.replace(re, '').replace(SEP_EDGE_RE, '');
  const m = /^(.*\S)\s+((?:19|20)\d{2})$/.exec(s);
  if (m && Number(m[2]) >= RULES.limits.minYear && Number(m[2]) <= RULES.limits.maxYear) s = m[1];
  return s;
}

/** 별칭 표 적용: 표기 변형이면 표시 제목으로 바꾼다 / apply the alias table */
function aliasTitle(/** @type {string} */ title) {
  if (!aliasMap) {
    aliasMap = new Map();
    for (const [variant, display] of Object.entries(RULES.aliases)) aliasMap.set(makeKey(variant), display);
    for (const [k, display] of userAliases) aliasMap.set(k, display); // 같은 변형이면 사용자 값 우선
  }
  return aliasMap.get(makeKey(title)) ?? title;
}

/** 폴더 이름 → 시즌 정보 / folder name → season info */
function seasonOf(/** @type {string} */ name) {
  const f = scrub(name).text; // 괄호·연도·ID 태그를 걷어낸 이름 / without brackets, years and ID tags
  for (const re of RULES.specialFolder) if (re.test(f)) return /** @type {SeasonInfo} */ ({ season: 0, title: null });
  for (const re of RULES.seasonFolder) {
    const m = re.exec(f);
    const g = m && m.groups;
    if (g && g.n !== undefined) {
      const t = g.title ? cleanTitle(scrub(g.title).text) : null;
      return /** @type {SeasonInfo} */ ({ season: Number(g.n), title: t });
    }
  }
  return null;
}

/** relPath → 폴더 이름 목록(파일 이름 제외). null/빈 값이면 [] / folder segments of relPath (without the file name) */
function folderList(/** @type {unknown} */ relPath) {
  if (typeof relPath !== 'string') return [];
  const parts = str(relPath).split(/[\\/]/).filter((p) => p !== '');
  return parts.slice(0, -1);
}

/** 가장 가까운 시즌 폴더 / nearest season folder, with its index in `folders` */
function nearestSeason(/** @type {string[]} */ folders) {
  for (let i = folders.length - 1; i >= 0; i--) {
    const s = seasonOf(folders[i]);
    if (s) return { ...s, index: i };
  }
  return null;
}

/** 제목으로 쓸 수 있는 가장 가까운 폴더(시즌·일반 폴더는 건너뜀) / nearest usable folder title */
function folderTitle(/** @type {string[]} */ folders) {
  for (let i = folders.length - 1; i >= 0; i--) {
    const sf = seasonOf(folders[i]);
    if (sf) {
      if (sf.title && !tooShort(sf.title)) return sf.title;
      continue;
    }
    if (isGenericFolder(folders[i])) continue;
    const t = cleanTitle(scrub(folders[i]).text);
    if (!tooShort(t)) return t;
  }
  return null;
}

/** 이름 속 ID: 파일 이름 먼저, 그다음 가까운 폴더부터 / first ID tag: file name, then folders nearest-first */
function findId(/** @type {string} */ name, /** @type {string[]} */ folders) {
  const own = scrub(stripExt(name)).id;
  if (own) return own;
  for (let i = folders.length - 1; i >= 0; i--) {
    const id = scrub(folders[i]).id;
    if (id) return id;
  }
  return null;
}

/** YYMMDD|YYYYMMDD 문자열 → YYYYMMDD 정수 / date digits → YYYYMMDD integer */
function dateNumber(/** @type {string} */ d) {
  if (d.length === 8) return Number(d);
  const yy = Number(d.slice(0, 2));
  return (yy < 70 ? 2000 + yy : 1900 + yy) * 10000 + Number(d.slice(2));
}

/** 정리된 문장에서 회차 패턴을 찾는다 / find the first matching episode rule in cleaned text */
function matchEpisode(/** @type {string} */ text, /** @type {number | null} */ year) {
  for (const rule of RULES.episode) {
    if (rule.noYear && (year !== null || /(?<![0-9])(?:19|20)\d{2}(?![0-9])/.test(text))) continue;
    const m = rule.re.exec(text);
    if (!m) continue;
    const g = m.groups || {};
    const nums = g.eps ? (g.eps.match(/\d+/g) || []).map(Number) : [];
    const first = nums.length > 0 ? nums[0] : null;
    const last = nums.length > 1 ? nums[nums.length - 1] : null;
    const span = first !== null && last !== null ? last - first : 0;
    return /** @type {EpisodeMatch} */ ({
      rule,
      index: m.index,
      end: m.index + m[0].length,
      season: g.season !== undefined ? Number(g.season) : null,
      ep: first,
      epLast: last !== null && span > 0 && span <= RULES.limits.maxMultiSpan ? last : null,
      date: g.date ? dateNumber(g.date) : null,
    });
  }
  return null;
}

/** 파일 이름(확장자 제외)의 회차 패턴 + 앞쪽 제목 / episode pattern + the title in front of it */
function episodeOf(/** @type {string} */ stem) {
  const s = scrub(stem);
  const em = matchEpisode(s.text, s.year);
  if (!em) return null;
  let title = cleanTitle(s.text.slice(0, em.index));
  /** @type {number | null} */
  let date = null;
  const dm = RULES.titleDate.exec(title);
  if (dm && dm.groups) {
    const rest = cleanTitle(title.slice(0, dm.index));
    if (!tooShort(rest)) {
      title = rest;
      date = dateNumber(dm.groups.date);
    }
  }
  return { em, title, s, date };
}

/** 번호만 있는 이름("03", "01 - 제목", "01. 제목") / bare-number names */
function matchBare(/** @type {string} */ stem) {
  const pre = scrub(stem).pre.split(' ').filter((t, i) => t !== '' && (i === 0 || !isNoiseToken(t))).join(' ');
  const m = /^(\d{1,3})$/.exec(pre) || /^(\d{1,3})\s*[-.]\s+(.+)$/.exec(pre);
  return m ? { ep: Number(m[1]), rest: m[2] ? cleanTitle(m[2].replace(/[._]+/g, ' ')) : '' } : null;
}

/**
 * "NN 제목"·"NN.제목"·"NN-제목" 이름(R1) → 번호·제목, 아니면 null. 연도가 있거나 제목에 글자가 없으면 null(영화 모음 "12 Angry Men (1957)" 등).
 * "NN title" file name → { n, title }, or null (names with a year or without letters are not numbered episodes).
 */
function numberedName(/** @type {string} */ stem) {
  const s = scrub(stripSplit(stem));
  if (s.year !== null) return null;
  const pre = s.pre.split(' ').filter((t, i) => t !== '' && (i === 0 || !isNoiseToken(t))).join(' ');
  const m = /^(\d{1,3})(?:[\s._)-]+)(\S.*)$/.exec(pre);
  if (!m || !/\p{L}/u.test(m[2])) return null;
  const title = cleanTitle(m[2].replace(/[._]+/g, ' '));
  if (tooShort(title) || /(?:^|\s)(?:19|20)\d{2}(?:\s|$)/.test(title)) return null;
  return { n: Number(m[1]), title };
}

/**
 * R1: 회차 패턴이 없어도 같은 폴더에 "NN 제목" 영상이 서로 다른 번호로 3개 이상이면 폴더 이름 시리즈의 회차로 본다.
 * 일반 폴더(`movie`·`영화`…)·시즌 폴더·잘린 형제 목록에는 적용하지 않는다. 시리즈 제목은 호출한 쪽이 폴더에서 가져온다.
 * R1: ≥3 "NN title" videos with distinct numbers in one folder → episodes of a series named after the folder. Skipped for generic/season folders and truncated sibling lists.
 */
function numberedFolderEpisode(/** @type {string} */ stem, /** @type {string[]} */ folders, /** @type {SiblingInfo[]} */ vids, /** @type {SiblingsInput} */ siblings) {
  if (isTruncated(siblings) || folders.length === 0) return null;
  const own = numberedName(stem);
  if (!own) return null;
  const folder = folders[folders.length - 1];
  if (isGenericFolder(folder) || seasonOf(folder)) return null;
  const ft = cleanTitle(scrub(folder).text);
  if (tooShort(ft) || isGenericFolder(ft)) return null;
  const nums = new Set();
  for (const v of vids) {
    const vs = stripExt(v.fileName);
    const nn = numberedName(vs);
    if (nn && !episodeOf(vs)) nums.add(nn.n);
  }
  return nums.size >= 3 ? own : null;
}

/** 같은 폴더 영상 목록(자기 자신 포함, 상한 적용) / video siblings including self, capped */
function videoSiblings(/** @type {string} */ name, /** @type {SiblingsInput} */ siblings) {
  const items = Array.isArray(siblings) ? siblings : (siblings && siblings.items) || [];
  /** @type {SiblingInfo[]} */
  const vids = [];
  let hasSelf = false;
  for (const it of items) {
    if (!it || typeof it.fileName !== 'string' || (it.mediaType && it.mediaType !== 'video')) continue;
    const n = str(it.fileName);
    if (n === name) hasSelf = true;
    if (vids.length < RULES.limits.maxSiblingsScanned) vids.push({ fileName: n, sizeBytes: it.sizeBytes ?? null, mediaType: 'video' });
  }
  if (!hasSelf) vids.push({ fileName: name, sizeBytes: null, mediaType: 'video' });
  return vids;
}

function isTruncated(/** @type {SiblingsInput} */ siblings) {
  return !Array.isArray(siblings) && !!siblings && !!siblings.truncated;
}

/** 샘플 크기 규칙(V15·V19) / sample-size rule */
function isSample(/** @type {FileInfo} */ file, /** @type {SiblingInfo[]} */ vids) {
  const size = file.sizeBytes;
  if (typeof size !== 'number' || size < 0 || vids.length < 2) return false;
  const max = Math.max(...vids.map((v) => v.sizeBytes || 0));
  return max > 0 && size < max && size <= max * RULES.sample.maxShare && size < RULES.sample.maxBytes;
}

function isExcludedName(/** @type {string} */ stem) {
  return RULES.exclude.some((re) => re.test(stem));
}

/** 자연 정렬 비교(숫자는 값으로) / natural name order */
function naturalCompare(/** @type {string} */ a, /** @type {string} */ b) {
  const ra = a.toLowerCase().match(/\d+|\D+/g) || [];
  const rb = b.toLowerCase().match(/\d+|\D+/g) || [];
  for (let i = 0; i < Math.min(ra.length, rb.length); i++) {
    if (ra[i] === rb[i]) continue;
    const na = /^\d/.test(ra[i]) && /^\d/.test(rb[i]);
    if (na) return Number(ra[i]) - Number(rb[i]) || (ra[i] < rb[i] ? -1 : 1);
    return ra[i] < rb[i] ? -1 : 1;
  }
  return ra.length - rb.length;
}

/** 분할 파일 표시(CD1·_1)를 지운 이름 / name without split-file markers */
function stripSplit(/** @type {string} */ stem) {
  let s = stem;
  for (const re of RULES.splitPart) s = s.replace(re, ' ');
  return s.replace(/\s+/g, ' ').trim();
}

/**
 * "제목 NN [꼬리]" 형태 → 접두 제목·번호. 연도가 있거나 번호가 없으면 null.
 * "Title NN [tag]" → { title, n, padded }, or null (years and unnumbered names are not prefix episodes).
 */
function prefixNumber(/** @type {string} */ stem) {
  const s = scrub(stripSplit(stem));
  if (s.year !== null) return null;
  let t = s.text.split(' ').filter((x, i) => x !== '' && (i === 0 || !isNoiseToken(x))).join(' ');
  for (const re of RULES.trailTag) t = t.replace(re, '');
  const m = /^(.*\S)\s+(\d{1,3})$/.exec(t);
  if (!m) return null;
  const title = cleanTitle(m[1]);
  if (tooShort(title) || /(?:^|\s)(?:19|20)\d{2}(?:\s|$)/.test(title)) return null;
  const n = Number(m[2]);
  return n >= 1 ? { title, n, padded: m[2].length > 1 && (m[2][0] === '0' || n >= 10) } : null;
}

/**
 * 접두 + 번호 이름을 회차로 볼지 판정: 같은 접두의 번호 형제가 3개 이상이어야 한다.
 * 접두 = 폴더 이름 → prefixFolder, 아니면 0 채운(또는 10 이상) 번호일 때만 prefixSiblings(확인 필요).
 * Prefix-number episode check: ≥3 numbered siblings sharing the prefix; prefix = folder → prefixFolder, else padded numbers only (review).
 */
function prefixEpisode(/** @type {string} */ stem, /** @type {string[]} */ folders, /** @type {SiblingInfo[]} */ vids) {
  const own = prefixNumber(stem);
  if (!own) return null;
  const key = makeKey(own.title);
  let count = 0;
  let padded = false;
  for (const v of vids) {
    const p = prefixNumber(stripExt(v.fileName));
    if (p && makeKey(p.title) === key) {
      count++;
      padded = padded || p.padded;
    }
  }
  if (count < 3) return null;
  const ft = folderTitle(folders);
  if (ft !== null && makeKey(ft) === key) return { ...own, conf: 'prefixFolder' };
  return padded ? { ...own, conf: 'prefixSiblings' } : null;
}

/**
 * 방송 클립 이름("[클립] … [프로그램 시즌4_English] _ KBS 220814 방송") → 회차 분석 결과, 아니면 null.
 * Broadcast-clip name → episode analysis (series = program, label = clip title, sort = date), or null.
 * @returns {Analysis | null}
 */
function clipOf(/** @type {string} */ stem) {
  const t = RULES.clipTail.exec(stem);
  if (!t || !t.groups) return null;
  const head = stem.slice(0, t.index);
  const groups = [...head.matchAll(/\[([^\]]+)\]/g)];
  if (groups.length === 0) return null;
  const last = groups[groups.length - 1];
  const sepAt = last[1].indexOf(RULES.clipProgramSep);
  if (head.slice(last.index + last[0].length).replace(SEP_EDGE_RE, '') !== '' || (groups.length < 2 && sepAt < 0)) return null;
  let program = sanitize(sepAt >= 0 ? last[1].slice(0, sepAt) : last[1]);
  /** @type {number | null} */
  let season = null;
  const sm = RULES.titleSeason.exec(program);
  if (sm && sm.groups) {
    program = sm.groups.title;
    season = Number(sm.groups.n);
  }
  program = cleanTitle(program);
  if (tooShort(program)) return null;
  const clip = sanitize(head.slice(0, last.index).replace(/[[\]]/g, ' '));
  return {
    kind: 'episode',
    series: program,
    id: null,
    titleSrc: 'file',
    season,
    ep: null,
    epLast: null,
    date: dateNumber(t.groups.date),
    epConf: 'clip',
    suffix: truncate(clip, 80),
  };
}

/** 영화 제목 조각: 연도·잡음 앞까지가 제목 / movie title part: cut at year or first noise word */
function movieParts(/** @type {string} */ stem) {
  const s = scrub(stripSplit(stem));
  let tokens = s.text.split(' ').filter((t) => t !== '');
  const ni = tokens.findIndex((t, i) => i > 0 && isNoiseToken(t));
  if (ni > 0) tokens = tokens.slice(0, ni);
  let year = s.year;
  if (year === null) {
    for (let i = tokens.length - 1; i >= 1; i--) {
      const y = /^(?:19|20)\d{2}$/.test(tokens[i]) ? Number(tokens[i]) : 0;
      if (y >= RULES.limits.minYear && y <= RULES.limits.maxYear) {
        year = y;
        tokens = tokens.slice(0, i);
        break;
      }
    }
  }
  return { title: tokens.join(' ').replace(SEP_EDGE_RE, ''), year };
}

/** 속편 표시를 떼어 낸다 / strip the sequel marker → { base, seq } */
function splitSequel(/** @type {string} */ title) {
  for (const re of RULES.sequel) {
    const m = re.exec(title);
    if (!m || m.index === 0) continue;
    const raw = m[1];
    const n = /^\d+$/.test(raw) ? Number(raw) : ROMAN[raw.toUpperCase()];
    const base = title.slice(0, m.index).replace(SEP_EDGE_RE, '');
    if (n >= 1 && n <= 99 && !tooShort(base)) return { base, seq: n };
  }
  return { base: title, seq: 1 };
}

/** 제목 별칭 → 속편 분리 → 별칭(기준 제목) / alias → sequel split → alias on the base */
function movieTitleParts(/** @type {string} */ title) {
  const sp = splitSequel(aliasTitle(title));
  return { base: aliasTitle(sp.base), seq: sp.seq };
}

/** 영화 모음 폴더 판정: 회차 패턴 형제가 없고 서로 다른 제목 key 가 2개 이상 / loose movie folder detection */
function isLooseFolder(/** @type {SiblingInfo[]} */ vids) {
  if (vids.length < 2) return false;
  const keys = new Set();
  for (const v of vids) {
    const stem = stripExt(v.fileName);
    if (episodeOf(stem)) return false;
    if (matchBare(stem)) continue;
    const t = movieParts(stem).title;
    if (RULES.genericName.some((re) => re.test(t))) continue; // CD1·movie 같은 일반 이름은 제목 구분에 쓰지 않는다
    const k = makeKey(movieTitleParts(t).base);
    if (k) keys.add(k);
  }
  return keys.size >= 2;
}

/**
 * 파일 하나를 분석한다: 구성 밖 / 회차 / 판단 불가 / 영화 후보(none).
 * Analyse one file: excluded / episode / unresolved / none (movie candidate).
 * @returns {Analysis}
 */
function analyze(/** @type {FileInfo} */ file, /** @type {SiblingsInput} */ siblings) {
  const name = sanitize(str(file.fileName));
  if (!name) return { kind: 'excluded' };
  const folders = folderList(file.relPath);
  const stem = stripExt(name);
  if (folders.some((f) => RULES.extraFolder.some((re) => re.test(f.trim())))) return { kind: 'excluded' };
  if (isExcludedName(stem)) return { kind: 'excluded' };
  const vids = videoSiblings(name, siblings);
  if (isSample(file, vids)) return { kind: 'excluded' };
  const clip = clipOf(stem);
  if (clip) return clip;

  const season = nearestSeason(folders);
  const inSeasonFolder = season !== null && season.index === folders.length - 1;
  const hit = episodeOf(stem);
  let epConf = 'pattern';
  let ep = null;
  let epLast = null;
  let date = null;
  let seasonNo = null;
  let fileTitle = '';
  let suffix = '';
  let fromOrder = false;
  let numbered = false;

  if (hit) {
    ({ ep, epLast, date } = hit.em);
    if (date === null) date = hit.date;
    seasonNo = hit.em.season;
    epConf = hit.em.rule.conf;
    fileTitle = hit.title;
    const ts = RULES.titleSeason.exec(fileTitle);
    if (ts && ts.groups && seasonNo === null && !tooShort(ts.groups.title)) {
      // 제목 끝 "시즌2" → 시즌 노드 / trailing "Season 2" in the file title becomes the season
      fileTitle = ts.groups.title;
      seasonNo = Number(ts.groups.n);
    }
    if (season !== null && season.season === 0) {
      // 스페셜 폴더: 제목 끝의 "스페셜" 은 시리즈 이름이 아니다 / Specials folder: trailing "Specials" is not part of the series title
      for (const re of RULES.specialSuffix) fileTitle = fileTitle.replace(re, '');
    }
    const after = cleanTitle(hit.s.text.slice(hit.em.end));
    suffix = /[\p{L}]/u.test(after) && Array.from(after).length <= 80 ? after : '';
  } else {
    const bare = matchBare(stem);
    const bareCount = bare && !inSeasonFolder ? vids.filter((v) => matchBare(stripExt(v.fileName))).length : 0; // 번호만 있는 파일일 때만 센다(CPU)
    const px = !bare && !inSeasonFolder ? prefixEpisode(stem, folders, vids) : null; // 접두 + 번호 이름("드라마 01") / prefix-number name
    if (px) {
      ep = px.n;
      epConf = px.conf;
      fileTitle = px.title;
    } else if (bare && (inSeasonFolder || bareCount >= 2)) {
      ep = bare.ep;
      epConf = 'bareNumber';
      suffix = bare.rest;
    } else if (inSeasonFolder) {
      // 시즌 폴더 안, 번호가 전혀 없는 영상만 있을 때 → 이름 순서로 회차 배정 / unnumbered videos in a season folder → name order
      const others = vids.filter((v) => !isExcludedName(stripExt(v.fileName)));
      const unnumbered = others.filter((v) => !episodeOf(stripExt(v.fileName)) && !matchBare(stripExt(v.fileName)));
      if (isTruncated(siblings) || unnumbered.length !== others.length || others.length < 2 || others.length > RULES.limits.byOrderMaxSiblings) {
        return { kind: 'unresolved' };
      }
      unnumbered.sort((a, b) => naturalCompare(a.fileName, b.fileName));
      ep = unnumbered.findIndex((v) => v.fileName === name) + 1;
      epConf = 'byOrder';
      fromOrder = true;
    } else {
      const nf = numberedFolderEpisode(stem, folders, vids, siblings);
      if (!nf) return { kind: 'none' };
      ep = nf.n;
      epConf = 'numberedFolder';
      suffix = truncate(nf.title, 80);
      numbered = true;
    }
    if (!px && !fromOrder && !numbered && !inSeasonFolder && isLooseFolder(vids)) return { kind: 'none' };
  }

  const useFile = !tooShort(fileTitle);
  const raw = useFile ? fileTitle : folderTitle(folders);
  if (raw === null) return { kind: 'unresolved' };
  return {
    kind: 'episode',
    series: raw,
    id: findId(name, folders),
    titleSrc: useFile ? 'file' : 'folder',
    season: seasonNo !== null ? seasonNo : season ? season.season : null,
    ep,
    epLast,
    date,
    epConf,
    suffix,
  };
}

const p2 = (/** @type {number} */ n) => String(n).padStart(2, '0');

/**
 * 노드 하나(key 비면 null) / one node, or null when the key would be empty
 * @param {string} key
 * @param {string} title
 * @param {number} [sort]
 */
function node(key, title, sort) {
  const t = truncate(sanitize(title), 200);
  const k = truncate(key.trim(), 128);
  if (!k || !t) return null;
  return sort === undefined ? { key: k, title: t } : { key: k, title: t, sort };
}

/** 회차 경로: 시리즈 > (시즌) / episode path: series > (season)
 * @returns {MamStructureResult} */
function episodeResult(/** @type {Extract<Analysis, { kind: 'episode' }>} */ a) {
  const title = aliasTitle(a.series);
  const series = node(a.id ? a.id : makeKey(title), title);
  if (!series) return null;
  /** @type {NonNullable<ReturnType<typeof node>>[]} */
  const path = [series];
  if (a.season !== null) {
    const label = a.season === 0 ? RULES.text.special : RULES.text.season.replace('{n}', String(a.season));
    const sn = node(`s${p2(a.season)}`, label, a.season);
    if (!sn) return null;
    path.push(sn);
  }
  const sort = a.ep !== null ? a.ep : a.date;
  if (sort === null || sort > 999999999) return null;
  let tag = a.ep !== null ? `E${p2(a.ep)}` : '';
  if (a.epLast !== null) tag += `–E${p2(a.epLast)}`;
  if (a.season !== null && a.ep !== null) tag = `S${p2(a.season)}${tag}`;
  if (a.date !== null) {
    const d = String(a.date);
    tag += `${tag ? ' · ' : ''}${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6)}`;
  }
  const conf = Math.min(RULES.confidence[/** @type {keyof typeof RULES.confidence} */ (a.epConf)], RULES.confidence[a.titleSrc === 'file' ? 'pattern' : 'folderTitle']);
  const label = truncate(sanitize(a.suffix ? `${tag} — ${a.suffix}` : tag), 200);
  return { path, sort, label, confidence: conf };
}

/** 제목 1단 경로(회차 없음): 정렬 = 속편 번호 → 연도 / one-level title path (no episode): sort = sequel number then year
 * @returns {MamStructureResult} */
function titleResult(/** @type {FileInfo} */ file, /** @type {SiblingsInput} */ siblings) {
  const name = sanitize(str(file.fileName));
  const folders = folderList(file.relPath);
  let { title, year } = movieParts(stripExt(name));
  let src = 'file';
  if (year === null && RULES.notMovie.some((re) => re.test(title))) return null;
  if (makeKey(title) === '' || RULES.genericName.some((re) => re.test(title))) {
    // 파일 이름이 비었거나 일반 이름 → 폴더 이름. 모음 폴더면 폴더 이름을 제목으로 쓰지 않는다.
    if (isLooseFolder(videoSiblings(name, siblings))) return null;
    const f = folders.filter((x) => !isGenericFolder(x) && !seasonOf(x));
    const parts = f.length > 0 ? movieParts(f[f.length - 1]) : null;
    if (!parts || tooShort(parts.title)) return null;
    ({ title } = parts);
    year = year ?? parts.year;
    src = 'folder';
  }
  const mp = movieTitleParts(title);
  const series = node(makeKey(mp.base), mp.base);
  if (!series) return null;
  const c = RULES.confidence;
  let conf = src === 'folder' ? c.folderTitle : year !== null ? c.movieYear : c.movieNoYear;
  if (Array.from(makeKey(mp.base)).length < 2) conf = Math.min(conf, c.movieShort);
  const full = mp.seq > 1 ? `${mp.base} ${mp.seq}` : mp.base;
  return {
    path: [series],
    sort: mp.seq * 10000 + (year ?? 0),
    label: truncate(sanitize(year !== null ? `${full} (${year})` : full), 200),
    confidence: conf,
  };
}

// =====================================================================================================
// ③ TMDB 연결 판단 / TMDB link decision
//    규칙(E7): `ref` 는 1단 노드 입력(key·title)과 호스트 캐시만의 함수다 — 파일 연도·회차/제목 경로·시즌 유무·폴더 같은 자산별 신호를 쓰지 않는다.
//    예외는 사용자 설정 `excludeFolders` 뿐이다(자산별, `ref` 를 만들지 않음).
//    Rule (E7): `ref` depends ONLY on the depth-1 node input (key, title) and the host cache — never on per-asset signals (the sole exception is the user's `excludeFolders`).
// =====================================================================================================

const TMDB_RULES = {
  languages: ['ko-KR', 'en-US', 'ja-JP', 'de-DE', 'es-ES', 'fr-FR'],
  fallbackLanguage: 'en-US',
  // 점수 구간: ≥ minConfidence(설정, 기본 0.9) 자동 연결 · 0.7 이상은 확인 필요 · 그 아래는 연결 없음. 0.6 미만은 설정과 무관하게 연결하지 않는다.
  // Score bands: ≥ settings.minConfidence auto-link; ≥ 0.7 review; below → no link. Below 0.6 is never linked whatever the setting says.
  strongScore: 0.9,
  reviewScore: 0.7,
  floorScore: 0.6,
  defaultMinConfidence: 0.9,
  // 질의가 후보 제목에 포함될 때(유형 4)의 점수 범위 / score range when the query is contained in a candidate title
  containedMin: 0.7,
  containedMax: 0.8,
  maxId: 2147483647,
  maxQueryChars: 100,
  maxSeason: 1000,
  maxEpisode: 10000,
  memoMax: 2000,
  limits: { patterns: 50, patternChars: 200, folders: 200, folderChars: 260 },

  // 코드형·비작품 제목(유형 2·7) — 소문자 제목에 적용. 맞으면 TMDB 로 보내지 않는다(`ref: null`).
  // Code-like / non-work titles (lowercased) — never sent to TMDB (`ref: null`).
  codeTitle: [
    /(?:^|[\s_-])fc2(?:[\s_-]?ppv)?[\s_-]?\d{4,}/,
    /(?:^|[\s_-])1pon(?:do)?(?:[\s_-]|$)/,
    /(?:^|[\s_-])(?:carib(?:bean)?(?:com)?(?:pr)?|heyzo|10musume|paco(?:pacomama)?|pacopacomama|tokyo[\s_-]?hot|hey[\s_-]?douga)(?:[\s_-]|$)/,
    /^[a-z]{2,6}-?\d{3,5}$/, //   품번 ABP-123 / ABP123
    /^\d{6}[\s_-]\d{2,3}(?:[\s_-][a-z0-9]+)?$/, // 날짜형 품번 010120_001
  ],
  // 편성 접두 제거(유형 3) — 제거한 결과가 너무 짧으면 원래 제목을 쓴다 / broadcast-slot prefixes (kept as-is if the rest is too short)
  prefix: [
    /^(?:월화|수목|금토|토일|주말|일일|평일|아침|저녁)\s?(?:드라마|연속극)\s+/,
    /^(?:KBS ?[12]?|MBC|SBS|JTBC|tvN|TV조선|채널 ?A|MBN|EBS ?[12]?|ENA|OCN|Mnet|iHQ)\s+(?:창사\s?)?(?:특집\s+)?/i,
  ],
  // 편성 접미 제거 — "일밤 2부", "… 특집" / broadcast-slot suffixes
  airSuffix: [/\s+\d{1,2}\s?부$/, /\s+(?:신년|추석|설|창사)?\s?특집$/],
  // 부가 영상 접미(유형 3): 떼고 부모 작품으로 검색하되 결과는 항상 확인 필요 / extra-video suffix: search the parent work, always review
  extraSuffix: [/\s+(?:비하인드|스페셜|에필로그|특별판|하드털이|메이킹|making cut|SP)$/i],
  // 제목 속 시즌 번호(유형 4) / season number inside the title
  seasonTail: [/\s+(?:시즌|season|series)\s?\d{1,2}$/i, /\s+S\d{1,2}$/, /\s+제?\s?\d{1,2}\s?기$/],
  // 이름 속 TMDB ID 태그 key (파서가 회차 경로에만 만든다) / key produced by the parser from a `[tmdbid-N]` tag
  tagKey: /^tmdb:(\d{1,10})$/,
};

/**
 * @typedef {{ language: string | undefined, minConfidence: number, patterns: RegExp[], folders: string[], episodeTitles: boolean }} TmdbSettings
 * @typedef {{ id: number, type: 'tv' | 'movie', title: string, originalTitle: string, voteCount: number, popularity: number }} Cand
 * @typedef {{ kind: 'omit' } | { kind: 'null' } | { kind: 'link', ref: MamTmdbWorkRef }} Decision
 */

/** @type {TmdbSettings} */
const DEFAULT_SETTINGS = { language: undefined, minConfidence: TMDB_RULES.defaultMinConfidence, patterns: [], folders: [], episodeTitles: true };
/** @type {TmdbSettings} */
let settings = DEFAULT_SETTINGS;
/** 히트만 기억하는 검색 메모(`언어|질의` → 응답). stale 응답·미스는 넣지 않는다. 설정 revision 이 바뀌면 비운다. / hit-only memo, cleared on settings change */
const memo = new Map();

/** 문자열 목록 설정: 문자열만, 공백 정리 후 비어 있지 않고 `maxChars` 이하인 것만, 최대 `maxItems` 개 / string list setting */
function cleanStrings(/** @type {unknown} */ v, /** @type {number} */ maxItems, /** @type {number} */ maxChars) {
  /** @type {string[]} */
  const out = [];
  if (!Array.isArray(v)) return out;
  for (const x of v) {
    if (out.length >= maxItems) break;
    if (typeof x !== 'string') continue;
    const t = sanitize(str(x));
    if (t !== '' && Array.from(t).length <= maxChars) out.push(t);
  }
  return out;
}

/** 사용자 정규식 한 개를 컴파일(잘못된 식은 null) / compile one user regex, null when invalid */
function compilePattern(/** @type {string} */ src) {
  for (const flags of ['iu', 'i']) {
    try {
      return new RegExp(src, flags);
    } catch (e) {
      // 다음 플래그로 / try the next flag set
    }
  }
  return null;
}

/** 폴더 접두 정규화: `\` → `/`, 앞뒤 `/` 제거, 소문자 / normalise a folder prefix */
function normFolder(/** @type {string} */ p) {
  return str(p).replace(/\\/g, '/').split('/').filter((x) => x.trim() !== '').map((x) => x.trim()).join('/').toLowerCase();
}

/** `settings.get` 값 → 검증된 설정. 잘못된 값은 항목별로 기본값 / validated settings, invalid values fall back per key */
function buildSettings(/** @type {Record<string, unknown>} */ vals) {
  const L = TMDB_RULES.limits;
  const lang = typeof vals.language === 'string' ? vals.language.trim() : '';
  const mc = vals.minConfidence;
  /** @type {RegExp[]} */
  const patterns = [];
  for (const src of cleanStrings(vals.excludeTitlePatterns, L.patterns, L.patternChars)) {
    const re = compilePattern(src);
    if (re) patterns.push(re);
  }
  return {
    language: TMDB_RULES.languages.includes(lang) ? lang : undefined,
    minConfidence: typeof mc === 'number' && Number.isFinite(mc) ? Math.min(1, Math.max(0, mc)) : TMDB_RULES.defaultMinConfidence,
    patterns,
    folders: cleanStrings(vals.excludeFolders, L.folders, L.folderChars).map(normFolder).filter((f) => f !== ''),
    episodeTitles: typeof vals.episodeTitles === 'boolean' ? vals.episodeTitles : true,
  };
}

/**
 * `settings.get` 을 읽어 사용자 표·TMDB 설정을 갱신한다. 어떤 오류든(구 호스트의 `unknown_method` 포함) 빈 설정·기본 설정으로 본다.
 * revision 이 그대로면 아무것도 다시 만들지 않는다. 호스트가 revision 을 주지 않으면(`""`) 설정 없음으로 본다.
 * `tmdbApiKey`(비밀)는 호스트가 `settings.get` 에서 빼므로 여기서 볼 수 없다.
 * Read `settings.get`; any failure means empty/default settings. Rebuilt only when `revision` changes. The secret key never reaches the plugin.
 */
function refreshSettings() {
  /** @type {unknown} */
  let res = null;
  try {
    // 마지막으로 반영한 revision 을 넘기면 호스트가 값 전체(최대 64 KiB)를 복사·직렬화하지 않고 `unchanged` 만 준다
    res = mam.host.call('settings.get', settingsRevision === null ? {} : { ifRevision: settingsRevision });
  } catch (e) {
    res = null;
    // `ifRevision` 를 모르는 호스트(bad_request)는 값을 통째로 받는 형태로 한 번 더 부른다
    if (settingsRevision !== null && /** @type {MamHostError} */ (e).code === 'bad_request') {
      try {
        res = mam.host.call('settings.get', {});
      } catch (e2) {
        res = null;
      }
    }
  }
  const r = /** @type {{ values?: unknown, revision?: unknown, unchanged?: unknown } | null} */ (res && typeof res === 'object' ? res : null);
  const revision = r && typeof r.revision === 'string' ? r.revision : '';
  // `{ unchanged: true, revision }` 은 넘긴 revision 과 같을 때만 오므로 여기서 반환된다 (값 없는 다른 revision 은 설정 없음으로 본다)
  if (revision === settingsRevision) return;
  const vals = r && r.values && typeof r.values === 'object' && !Array.isArray(r.values) ? /** @type {Record<string, unknown>} */ (r.values) : {};
  const usable = revision !== '';

  userAliases = new Map();
  const raw = usable ? vals.aliases : null;
  if (raw && typeof raw === 'object' && !Array.isArray(raw)) {
    for (const [variant, display] of Object.entries(raw)) {
      if (userAliases.size >= SETTINGS_LIMITS.aliases) break;
      if (typeof display !== 'string') continue;
      const v = sanitize(str(variant));
      const d = sanitize(str(display));
      const k = makeKey(v);
      if (k === '' || d === '' || Array.from(v).length > SETTINGS_LIMITS.aliasChars || Array.from(d).length > SETTINGS_LIMITS.aliasChars) continue;
      userAliases.set(k, d);
    }
  }
  userNoise = new Set(usable ? cleanStrings(vals.extraNoise, SETTINGS_LIMITS.items, SETTINGS_LIMITS.itemChars).map((t) => t.replace(/^-+|-+$/g, '').toLowerCase()).filter((t) => t !== '' && !/\s/.test(t)) : []);
  userGenericFolders = new Set(usable ? cleanStrings(vals.extraGenericFolders, SETTINGS_LIMITS.items, SETTINGS_LIMITS.itemChars).map((t) => t.toLowerCase()) : []);
  aliasMap = null;
  noiseSet = null;
  settings = usable ? buildSettings(vals) : DEFAULT_SETTINGS;
  memo.clear();
  settingsRevision = revision;
}

/** 소문자 제목이 코드형·비작품이거나 사용자 제외 패턴에 맞는가 / code-like title or user exclusion pattern */
function titleExcluded(/** @type {string} */ title) {
  const t = sanitize(str(title));
  const lower = t.toLowerCase();
  return TMDB_RULES.codeTitle.some((re) => re.test(lower)) || settings.patterns.some((re) => re.test(t));
}

/** 자산이 제외 폴더(관리 폴더 기준 상대 경로 접두) 아래인가 / asset is under an excluded folder */
function folderExcluded(/** @type {unknown} */ relPath) {
  if (settings.folders.length === 0) return false;
  const dir = folderList(relPath).join('/').toLowerCase();
  return settings.folders.some((f) => dir === f || dir.startsWith(`${f}/`));
}

/**
 * 노드 제목 → 검색 질의. 편성 접두·접미와 제목 속 시즌 번호를 걷어 낸다. 부가 영상 접미가 있으면 `review` (부모 작품으로 검색, 단독 연결은 확인 필요).
 * Node title → search query; `review` is set for extra-video suffixes.
 * @returns {{ query: string, review: boolean } | null}
 */
function buildQuery(/** @type {string} */ title) {
  let s = sanitize(str(title));
  let review = false;
  for (const re of TMDB_RULES.prefix) {
    const n = s.replace(re, '').trim();
    if (n !== s && !tooShort(n)) s = n;
  }
  for (const re of TMDB_RULES.extraSuffix) {
    const n = s.replace(re, '').replace(SEP_EDGE_RE, '');
    if (n !== s && !tooShort(n)) {
      s = n;
      review = true;
    }
  }
  for (const re of [...TMDB_RULES.airSuffix, ...TMDB_RULES.seasonTail]) {
    const n = s.replace(re, '').replace(SEP_EDGE_RE, '');
    if (n !== s && !tooShort(n)) s = n;
  }
  // 호스트 질의 가드(경로 모양·드라이브 접두)에 걸리지 않게 / keep clear of the host query guard
  s = truncate(sanitize(s.replace(/[\\/]+/g, ' ').replace(/^([A-Za-z]):/, '$1 ')), TMDB_RULES.maxQueryChars);
  return tooShort(s) ? null : { query: s, review };
}

/** 비교용 정규형: NFKC + 소문자 + 문자·숫자만 / comparison form: NFKC, lowercase, letters and digits only */
function simNorm(/** @type {unknown} */ v) {
  return typeof v === 'string' ? v.normalize('NFKC').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '') : '';
}

/** 문자 bigram Dice 계수 / character-bigram Dice coefficient */
function dice(/** @type {string} */ a, /** @type {string} */ b) {
  const ca = Array.from(a);
  const cb = Array.from(b);
  if (ca.length < 2 || cb.length < 2) return 0;
  /** @type {Map<string, number>} */
  const grams = new Map();
  for (let i = 0; i < ca.length - 1; i++) {
    const g = ca[i] + ca[i + 1];
    grams.set(g, (grams.get(g) || 0) + 1);
  }
  let overlap = 0;
  for (let i = 0; i < cb.length - 1; i++) {
    const g = cb[i] + cb[i + 1];
    const n = grams.get(g) || 0;
    if (n > 0) {
      overlap++;
      grams.set(g, n - 1);
    }
  }
  return (2 * overlap) / (ca.length - 1 + cb.length - 1);
}

/** 질의가 너무 짧아 "포함"이 우연일 수 있는가(라틴 3자 이하, 한자·한글 1자) / query too short for a meaningful containment */
function tooShortToContain(/** @type {string} */ nq) {
  const cp = Array.from(nq);
  return cp.length < 2 || (cp.length < 4 && !cp.some((c) => CJK_RE.test(c)));
}

/** 질의와 후보 제목의 유사도 0..1: 같으면 1, 질의가 후보에 포함되면 0.7~0.8, 아니면 Dice / similarity of query and candidate title */
function similarity(/** @type {string} */ query, /** @type {unknown} */ candidate) {
  const nq = simNorm(query);
  const nc = simNorm(candidate);
  if (nq === '' || nc === '') return 0;
  if (nq === nc) return 1;
  const d = dice(nq, nc);
  if (nc.includes(nq) && !tooShortToContain(nq)) return Math.min(TMDB_RULES.containedMax, Math.max(d, TMDB_RULES.containedMin));
  return d;
}

/** 후보 한 건 검증(방어): `tv`·`movie` 만, 유효한 id. `person` 등은 호스트가 이미 걸러 주지만 믿지 않는다. / defensive candidate check */
function asCandidate(/** @type {unknown} */ c) {
  const o = /** @type {Record<string, unknown> | null} */ (c && typeof c === 'object' ? c : null);
  if (!o || (o.type !== 'tv' && o.type !== 'movie')) return null;
  const id = o.id;
  if (typeof id !== 'number' || !Number.isInteger(id) || id < 1 || id > TMDB_RULES.maxId) return null;
  return /** @type {Cand} */ ({
    id,
    type: o.type,
    title: typeof o.title === 'string' ? o.title : '',
    originalTitle: typeof o.originalTitle === 'string' ? o.originalTitle : '',
    voteCount: typeof o.voteCount === 'number' && Number.isFinite(o.voteCount) ? o.voteCount : 0,
    popularity: typeof o.popularity === 'number' && Number.isFinite(o.popularity) ? o.popularity : 0,
  });
}

/** 동점·동명 정렬: 투표 수 → 인기도 → id → TV 먼저. 같은 입력이면 항상 같은 순서 / deterministic tie-break */
function byVotes(/** @type {{ c: Cand }} */ a, /** @type {{ c: Cand }} */ b) {
  return b.c.voteCount - a.c.voteCount || b.c.popularity - a.c.popularity || a.c.id - b.c.id || (a.c.type === b.c.type ? 0 : a.c.type === 'tv' ? -1 : 1);
}

/**
 * `meta.search` 한 번(캐시만 읽음). 던지는 오류(`unavailable` 등)는 호출한 쪽이 잡는다. params 는 정확히 `{assetId, query, language?}`.
 * One `meta.search` call (cache only). Errors propagate. Params are exactly `{ assetId, query, language? }`.
 * @returns {{ language: string, results: unknown[] }}
 */
function search(/** @type {number} */ assetId, /** @type {string} */ query, /** @type {string | undefined} */ language) {
  const memoKey = `${language ?? ''}|${query}`;
  const known = memo.get(memoKey);
  if (known) return known;
  const params = language === undefined ? { assetId, query } : { assetId, query, language };
  const res = mam.host.call('meta.search', params);
  const out = { language: typeof res.language === 'string' ? res.language : language ?? '', results: Array.isArray(res.results) ? res.results : [] };
  if (res.stale !== true) {
    if (memo.size >= TMDB_RULES.memoMax) memo.delete(/** @type {string} */ (memo.keys().next().value));
    memo.set(memoKey, out);
  }
  return out;
}

/** 호스트가 던진 오류(코드 있음)인가 / a host-side error carrying a code */
function isHostError(/** @type {unknown} */ e) {
  return !!e && typeof e === 'object' && typeof (/** @type {{ code?: unknown }} */ (e).code) === 'string';
}

/**
 * 검색으로 노드를 연결한다. 미스·거절은 `omit`(ref 생략 — 호스트가 뒤에서 받은 뒤 다시 처리), 후보가 없거나 점수가 낮으면 `null`.
 * Link by search. Miss/rejection → `omit`; no candidate or low score → `null`.
 * @returns {Decision}
 */
function linkBySearch(/** @type {string} */ title, /** @type {number} */ assetId) {
  const q = buildQuery(title);
  if (!q) return { kind: 'null' };
  /** @type {{ c: Cand, s: number, t: Set<string> }[]} t = `언어|정규화 제목` / `lang|normalized title` */
  let scored = [];
  /** 후보를 (종류, id) 로 합친다: 점수는 언어별 최댓값 / merge by (type,id), keeping the best score */
  const absorb = (/** @type {unknown[]} */ list, /** @type {string} */ lang) => {
    const seen = new Map(scored.map((x) => [`${x.c.type}:${x.c.id}`, x]));
    for (const raw of list) {
      const c = asCandidate(raw);
      if (!c) continue;
      const s = Math.max(similarity(q.query, c.title), similarity(q.query, c.originalTitle));
      const nt = simNorm(c.title);
      const prev = seen.get(`${c.type}:${c.id}`);
      if (prev) {
        prev.s = Math.max(prev.s, s);
        prev.c.voteCount = Math.max(prev.c.voteCount, c.voteCount);
        prev.c.popularity = Math.max(prev.c.popularity, c.popularity);
        if (nt !== '') prev.t.add(`${lang}|${nt}`);
      } else {
        const x = { c, s, t: new Set(nt !== '' ? [`${lang}|${nt}`] : []) };
        seen.set(`${c.type}:${c.id}`, x);
        scored.push(x);
      }
    }
  };
  const best = () => scored.reduce((m, x) => Math.max(m, x.s), 0);
  try {
    const first = search(assetId, q.query, settings.language);
    absorb(first.results, first.language);
    if (best() < TMDB_RULES.strongScore && first.language !== TMDB_RULES.fallbackLanguage) {
      absorb(search(assetId, q.query, TMDB_RULES.fallbackLanguage).results, TMDB_RULES.fallbackLanguage);
    }
  } catch (e) {
    if (isHostError(e)) return { kind: 'omit' };
    throw e;
  }
  if (scored.length === 0) return { kind: 'null' };

  // 동명(E7): 0.9 이상이 둘 이상이면(TV·영화 합쳐서) 투표 수 최대 + 확인 필요 / same-name: ≥2 strong candidates → most votes + review
  const strong = scored.filter((x) => x.s >= TMDB_RULES.strongScore).sort(byVotes);
  scored = scored.sort((a, b) => b.s - a.s || byVotes(a, b));
  const top = scored[0];
  // 같은 제목(1.0.1): 최고 후보와 현지화 제목이 정확히 같은 다른 후보가 있으면(원제 불일치로 점수가 낮아도) 동명 — 같은 언어 응답의 제목끼리만 비교
  // Same localized title (1.0.1): another candidate with exactly the same normalized localized title as the best → same-name, even if its own score is low.
  const sameTitle = top.s >= TMDB_RULES.strongScore ? scored.filter((x) => x !== top && [...x.t].some((k) => top.t.has(k))) : [];
  const pool = strong.length >= 2 || sameTitle.length > 0 ? [...new Set([...strong, top, ...sameTitle])].sort(byVotes) : [];
  const sameName = pool.length >= 2;
  const pick = sameName ? pool[0] : top;
  const review = q.review || sameName;
  // 점수는 동명 묶음 중 최고 후보(top)의 값 — 투표 수로 고른 후보의 점수가 낮아도 연결 자체는 top 이 통과했기 때문 / confidence comes from the best-scoring candidate
  const score = sameName ? top.s : pick.s;
  const high = score >= settings.minConfidence && score >= TMDB_RULES.floorScore;
  if (!high && score < TMDB_RULES.reviewScore) return { kind: 'null' };
  /** @type {MamTmdbWorkRef} */
  const ref = { source: 'tmdb', type: pick.c.type, id: pick.c.id };
  if (!high || review) ref.review = true;
  return { kind: 'link', ref };
}

/**
 * 1단 노드의 연결 판단 — 노드 입력(key·title)과 캐시만 쓴다(E7).
 * ① 제목 제외 → `null` ② ID 태그 key → TV 직접 ③ 검색.
 * @returns {Decision}
 */
function decideNode(/** @type {{ key: string, title: string }} */ node, /** @type {number} */ assetId) {
  if (titleExcluded(node.title)) return { kind: 'null' };
  const tag = TMDB_RULES.tagKey.exec(node.key);
  if (tag) {
    const id = Number(tag[1]);
    if (id >= 1 && id <= TMDB_RULES.maxId) return { kind: 'link', ref: { source: 'tmdb', type: 'tv', id } };
  }
  return linkBySearch(node.title, assetId);
}

// =====================================================================================================
// ④ provider 진입점 / provider entry points (호출당 호스트 호출: settings.get + asset.get + asset.siblings + meta.status + meta.search 최대 2)
// =====================================================================================================

/** 자산 정보 + 형제 목록. 형제 조회가 거절되면(권한·범위) 형제 없음으로 계속한다. */
function loadContext(/** @type {number} */ assetId) {
  refreshSettings();
  const file = mam.host.call('asset.get', { assetId });
  if (file.mediaType !== 'video' || file.status !== 'active' || !file.fileName) return null;
  /** @type {SiblingsInput} */
  let siblings = null;
  try {
    siblings = mam.host.call('asset.siblings', { assetId });
  } catch (e) {
    const code = /** @type {MamHostError} */ (e).code;
    if (code !== 'permission_denied' && code !== 'not_found' && code !== 'unknown_method') throw e;
  }
  return { file, siblings };
}

/** 판단: 회차면 시리즈 > (시즌), 아니면 제목 1단. 같은 제목이면 TV·영화가 한 노드(key = 제목)로 합쳐진다. 시즌·회차 번호는 `ref` 용으로 함께 돌려준다.
 * Judgement: episode → series > (season); otherwise one-level title. Season/episode numbers are returned for the `ref` fields. */
function parseSeries(/** @type {FileInfo} */ file, /** @type {SiblingsInput} */ siblings) {
  const a = analyze(file, siblings);
  if (a.kind === 'episode') return { result: episodeResult(a), season: a.season, episode: a.ep };
  return { result: a.kind === 'none' ? titleResult(file, siblings) : null, season: /** @type {number | null} */ (null), episode: /** @type {number | null} */ (null) };
}

/**
 * TMDB 허용 여부 — `meta.status`(권한 불필요, 호출당 1회). 허용되지 않았거나(`granted: false`) 호스트가 모르거나(`unknown_method`)
 * 권한이 없으면(`permission_denied`) `false` — 이때는 `ref` 키를 **하나도** 내지 않는다(권한 없이 `ref` 를 내면 기록 전체가 거부된다).
 * 그 밖의 오류는 던진다(일시 오류를 "TMDB 없음" 으로 굳히지 않는다).
 * TMDB permission via `meta.status` (once per invocation). Not granted / unknown_method / permission_denied → no `ref` key at all.
 */
function tmdbGranted() {
  try {
    const res = mam.host.call('meta.status', {});
    return !!res && typeof res === 'object' && res.granted === true;
  } catch (e) {
    const code = /** @type {MamHostError} */ (e).code;
    if (code === 'unknown_method' || code === 'permission_denied') return false;
    throw e;
  }
}

/**
 * 파서 결과에 TMDB `ref` 를 붙인다.
 *  - 파서 결과 없음 · `excludeFolders` → `ref` 전부 생략(호출 0) · TMDB 허용 안 됨 → `ref` 전부 생략(= 시리즈 2.0.1 과 같은 출력)
 *  - 제목 제외 → `path[0].ref = null`(검색 0) · 미스 → `path[0].ref` 생략
 *  - 시즌·회차 `ref` 는 `episodeTitles` 이고 연결이 `tv`(또는 아직 미판단)일 때만, `movie` 면 `path[1].ref` 도 생략한다.
 * Attach TMDB refs to the parser result. No `ref` key at all when TMDB is not granted. Season/episode refs only for `tv` (or undecided) links.
 * @returns {MamStructureResult}
 */
function withRefs(/** @type {ReturnType<typeof parseSeries>} */ parsed, /** @type {FileInfo} */ file, /** @type {number} */ assetId) {
  const out = parsed.result;
  if (!out) return null;
  const root = out.path[0];
  if (!titleExcluded(root.title) && folderExcluded(file.relPath)) return out;
  if (!tmdbGranted()) return out;
  const d = decideNode(root, assetId);
  if (d.kind === 'null') {
    root.ref = null;
    return out;
  }
  if (d.kind === 'link') root.ref = d.ref;
  const tv = d.kind === 'omit' || d.ref.type === 'tv';
  const season = parsed.season;
  if (settings.episodeTitles && tv && season !== null && season >= 0 && season <= TMDB_RULES.maxSeason && out.path.length > 1) {
    out.path[1].ref = { source: 'tmdb', season };
    const ep = parsed.episode;
    out.ref = ep !== null && ep >= 0 && ep <= TMDB_RULES.maxEpisode ? { source: 'tmdb', season, episode: ep } : { source: 'tmdb', season };
  }
  return out;
}

mam.providers.register('series', (p) => {
  if (p.kind !== 'structure') return null;
  const ctx = loadContext(p.assetId);
  return ctx ? withRefs(parseSeries(ctx.file, ctx.siblings), ctx.file, p.assetId) : null;
});
