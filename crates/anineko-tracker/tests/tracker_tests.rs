use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anineko_core::{AirDay, BangumiAccountConfig, CollectionStatus, EpisodeStatus};
use anineko_tracker::{
    BangumiClient, BangumiClientConfig, BangumiSort, BangumiTracker, CollectionUpdateRequest,
    DEFAULT_USER_AGENT, EpisodeCollectionType, FileTokenStore, MemoryTokenStore, OAuthConfig,
    OAuthLoopbackSession, SearchSort, SearchSubjectsRequest, SessionRestoreOutcome, StoredToken,
    TokenStore, TrackerError, TrackerService, apply_user_episode_collections,
    calendar_to_schedule_days, matches_air_date_bounds, parse_calendar_json, parse_episodes_json,
    parse_oauth_token_response_json, parse_related_subjects_json, parse_search_response_json,
    parse_subject_json, parse_user_collections_json, parse_user_collections_page_json,
    parse_user_episodes_json, parse_user_profile_json, season_air_date_bounds,
    year_air_date_bounds,
};

const CALENDAR_FIXTURE: &str = r#"[
  {
    "weekday": { "en": "Fri", "cn": "星期五", "ja": "金曜日", "id": 5 },
    "items": [
      {
        "id": 400602,
        "type": 2,
        "name": "葬送のフリーレン",
        "name_cn": "葬送的芙莉莲",
        "summary": "打倒魔王之后的后日谈奇幻物语。",
        "air_date": "2023-09-29",
        "air_weekday": 5,
        "rating": { "total": 25000, "score": 8.9 },
        "rank": 12,
        "eps": 28,
        "images": {
          "large": "https://lain.bgm.tv/pic/cover/l/frieren.jpg",
          "common": "https://lain.bgm.tv/pic/cover/c/frieren.jpg",
          "medium": "https://lain.bgm.tv/pic/cover/m/frieren.jpg"
        }
      }
    ]
  },
  {
    "weekday": { "en": "Thu", "cn": "星期四", "ja": "木曜日", "id": 4 },
    "items": [
      {
        "id": 395490,
        "type": 2,
        "name": "ダンジョン飯",
        "name_cn": "迷宫饭",
        "summary": "在迷宫里把魔物做成美味料理。",
        "air_date": "2024-01-04",
        "air_weekday": 4,
        "rating": { "total": 18000, "score": 8.4 },
        "rank": 48,
        "eps_count": 24,
        "images": {
          "common": "https://lain.bgm.tv/pic/cover/c/dungeon.jpg"
        }
      }
    ]
  }
]"#;

const SUBJECT_DETAIL_FIXTURE: &str = r#"{
  "id": 400602,
  "type": 2,
  "name": "葬送のフリーレン",
  "name_cn": "葬送的芙莉莲",
  "summary": "勇者一行打倒魔王后，长寿的精灵魔法使芙莉莲踏上理解人类的新旅程。",
  "date": "2023-09-29",
  "eps": 28,
  "total_episodes": 28,
  "rating": { "rank": 12, "total": 31200, "score": 8.9 },
  "images": {
    "large": "https://lain.bgm.tv/pic/cover/l/frieren.jpg",
    "common": "https://lain.bgm.tv/pic/cover/c/frieren.jpg",
    "medium": "https://lain.bgm.tv/pic/cover/m/frieren.jpg",
    "small": "https://lain.bgm.tv/pic/cover/s/frieren.jpg"
  },
  "tags": [
    { "name": "奇幻", "count": 9200 },
    { "name": "MADHOUSE", "count": 6400 },
    { "name": "治愈", "count": 7800 }
  ],
  "infobox": [
    { "key": "中文名", "value": "葬送的芙莉莲" },
    { "key": "放送星期", "value": "星期五" },
    { "key": "动画制作", "value": [{ "v": "MADHOUSE" }] }
  ]
}"#;

const SEARCH_FIXTURE: &str = r#"{
  "data": [
    {
      "id": 400602,
      "name": "葬送のフリーレン",
      "name_cn": "葬送的芙莉莲",
      "summary": "勇者一行打倒魔王后的旅程。",
      "date": "2023-09-29",
      "image": "https://lain.bgm.tv/pic/cover/l/frieren.jpg",
      "score": 8.9,
      "rank": 12,
      "eps": 28,
      "tags": [
        { "name": "奇幻", "count": 9200 },
        { "name": "冒险", "count": 5100 }
      ]
    }
  ],
  "total": 1,
  "limit": 20,
  "offset": 0
}"#;

const EPISODES_FIXTURE: &str = r#"{
  "data": [
    {
      "id": 1200002,
      "subject_id": 400602,
      "ep": 2,
      "sort": 2,
      "name": "別に魔法じゃなくたって…",
      "name_cn": "就算不是魔法也没关系",
      "airdate": "2023-09-29",
      "duration": "24m",
      "duration_seconds": 0
    },
    {
      "id": 1200001,
      "subject_id": 400602,
      "ep": 1,
      "sort": 1,
      "name": "冒険の終わり",
      "name_cn": "冒险的终点",
      "airdate": "2023-09-29",
      "duration": "00:24:10",
      "duration_seconds": 1450
    },
    {
      "id": 1200012,
      "subject_id": 400602,
      "ep": 12.5,
      "sort": 13,
      "name": "Recap",
      "name_cn": "总集篇",
      "airdate": "2023-12-22",
      "duration": "23:30",
      "duration_seconds": 0
    }
  ],
  "total": 3,
  "limit": 100,
  "offset": 0
}"#;

const USER_COLLECTIONS_FIXTURE: &str = r#"{
  "data": [
    {
      "subject_id": 400602,
      "subject_type": 2,
      "type": 3,
      "rate": 9,
      "ep_status": 7,
      "subject": {
        "id": 400602,
        "name": "葬送のフリーレン",
        "name_cn": "葬送的芙莉莲",
        "short_summary": "打倒魔王后的余韵。",
        "date": "2023-09-29",
        "eps": 28,
        "score": 8.9,
        "rank": 12,
        "images": {
          "large": "https://lain.bgm.tv/pic/cover/l/frieren.jpg"
        }
      }
    },
    {
      "subject_id": 395490,
      "subject_type": 2,
      "type": 1,
      "rate": 0,
      "ep_status": 0,
      "subject": {
        "id": 395490,
        "name": "ダンジョン飯",
        "name_cn": "迷宫饭",
        "short_summary": "迷宫美食。",
        "date": "2024-01-04",
        "eps": 24,
        "score": 8.4
      }
    }
  ],
  "total": 2,
  "limit": 50,
  "offset": 0
}"#;

const USER_EPISODES_FIXTURE: &str = r#"{
  "data": [
    {
      "type": 2,
      "episode": {
        "id": 1200001,
        "subject_id": 400602,
        "ep": 1,
        "sort": 1,
        "name": "冒険の終わり",
        "name_cn": "冒险的终点",
        "airdate": "2023-09-29",
        "duration_seconds": 1450
      }
    },
    {
      "type": 0,
      "episode": {
        "id": 1200002,
        "subject_id": 400602,
        "ep": 2,
        "sort": 2,
        "name": "別に魔法じゃなくたって…",
        "name_cn": "就算不是魔法也没关系",
        "airdate": "2023-09-29",
        "duration_seconds": 1440
      }
    }
  ],
  "total": 2,
  "limit": 100,
  "offset": 0
}"#;

const USER_PROFILE_FIXTURE: &str = r#"{
  "id": 88421,
  "username": "sena_nana",
  "nickname": "Sena",
  "avatar": {
    "large": "https://lain.bgm.tv/pic/user/l/88421.jpg",
    "medium": "https://lain.bgm.tv/pic/user/m/88421.jpg"
  }
}"#;

fn unique_temp_path(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "anineko-tracker-test-{label}-{}-{nanos}",
        std::process::id()
    ))
}

#[test]
fn parses_calendar_fixture_and_converts_to_schedule() {
    let calendar = parse_calendar_json(CALENDAR_FIXTURE).expect("parse calendar");
    assert_eq!(calendar.len(), 2);
    // Sorted by ISO weekday: Thursday (4) before Friday (5).
    assert_eq!(calendar[0].0, AirDay::Thursday);
    assert_eq!(calendar[0].1[0].id, 395490);
    assert_eq!(calendar[0].1[0].total_episodes, 24);
    assert_eq!(calendar[1].0, AirDay::Friday);
    assert_eq!(calendar[1].1[0].name_cn, "葬送的芙莉莲");
    assert_eq!(calendar[1].1[0].score, 8.9);
    assert_eq!(calendar[1].1[0].rank, Some(12));

    let schedule = calendar_to_schedule_days(&calendar);
    assert_eq!(schedule.len(), 2);
    assert_eq!(schedule[1].day, AirDay::Friday);
    assert_eq!(schedule[1].items[0].title_cn, "葬送的芙莉莲");
}

#[test]
fn parses_subject_detail_infobox_studio_weekday_and_sorted_tags() {
    let subject = parse_subject_json(SUBJECT_DETAIL_FIXTURE).expect("parse subject");
    assert_eq!(subject.id, 400602);
    assert_eq!(subject.studio.as_deref(), Some("MADHOUSE"));
    assert_eq!(subject.air_day, Some(AirDay::Friday));
    assert_eq!(subject.rank, Some(12));
    assert_eq!(subject.total_episodes, 28);
    // Tags sorted descending by count: 奇幻 (9200), 治愈 (7800), MADHOUSE (6400).
    assert_eq!(subject.tags, vec!["奇幻", "治愈", "MADHOUSE"]);
    assert_eq!(
        subject.images.poster_url,
        "https://lain.bgm.tv/pic/cover/l/frieren.jpg"
    );
}

#[test]
fn parses_search_response_fixture() {
    let result = parse_search_response_json(SEARCH_FIXTURE).expect("parse search");
    assert_eq!(result.total, 1);
    assert_eq!(result.limit, 20);
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].id, 400602);
    assert_eq!(
        result.items[0].images.poster_url,
        "https://lain.bgm.tv/pic/cover/l/frieren.jpg"
    );
}

#[test]
fn parses_episodes_and_merges_user_watched_state() {
    let mut episodes = parse_episodes_json(EPISODES_FIXTURE).expect("parse episodes");
    assert_eq!(episodes.len(), 3);
    // Sorted by sort_order: ep 1, ep 2, ep 12.5.
    assert_eq!(episodes[0].number, 1.0);
    assert_eq!(episodes[0].duration_secs, Some(1450));
    assert_eq!(episodes[1].number, 2.0);
    assert_eq!(episodes[1].duration_secs, Some(1440)); // parsed from "24m"
    assert_eq!(episodes[2].number, 12.5);
    assert_eq!(episodes[2].duration_secs, Some(1410)); // parsed from "23:30"

    let user_eps = parse_user_episodes_json(USER_EPISODES_FIXTURE).expect("parse user eps");
    apply_user_episode_collections(&mut episodes, &user_eps);
    assert_eq!(episodes[0].status, EpisodeStatus::Watched);
    assert_eq!(episodes[1].status, EpisodeStatus::Unwatched);
}

#[test]
fn parses_user_collections_and_profile() {
    let items = parse_user_collections_json(USER_COLLECTIONS_FIXTURE).expect("parse collections");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].collection, Some(CollectionStatus::Watching));
    assert_eq!(items[0].watched_episodes, 7);
    assert_eq!(items[1].collection, Some(CollectionStatus::Wish));

    let profile = parse_user_profile_json(USER_PROFILE_FIXTURE).expect("parse me");
    let config = BangumiAccountConfig::from(&profile);
    assert!(config.connected);
    assert_eq!(config.user_id, Some(88421));
    assert_eq!(config.username.as_deref(), Some("sena_nana"));
    assert_eq!(config.nickname.as_deref(), Some("Sena"));
}

#[test]
fn builds_bangumi_oauth_authorize_url() {
    let cfg = OAuthConfig::new("bgm12345", "http://127.0.0.1:48123/callback");
    let url = cfg.authorize_url(Some("csrf-xyz")).expect("authorize url");
    assert!(url.starts_with("https://bgm.tv/oauth/authorize?"));
    assert!(url.contains("client_id=bgm12345"));
    assert!(url.contains("response_type=code"));
    assert!(url.contains("state=csrf-xyz"));
}

#[test]
fn token_stores_round_trip_and_expiry() {
    let mem = MemoryTokenStore::default();
    assert!(mem.load().expect("empty").is_none());

    let token = StoredToken::from_access_token("pat-secret-123")
        .with_username("sena_nana")
        .with_refresh("ref-999", Some(2_000_000_000));
    assert!(!token.is_expired(1_900_000_000));
    assert!(token.is_expired(2_000_000_001));

    mem.save(&token).expect("save mem");
    assert_eq!(mem.load().expect("load mem"), Some(token.clone()));
    mem.delete().expect("delete mem");
    assert!(mem.load().expect("cleared").is_none());

    let dir = unique_temp_path("token-file");
    let file_store = FileTokenStore::new(dir.join("token.json"));
    file_store.save(&token).expect("save file");
    assert_eq!(file_store.load().expect("load file"), Some(token));
    file_store.delete().expect("delete file");
    assert!(file_store.load().expect("deleted").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_service_falls_back_to_demo_and_persists_checkins() {
    let dir = unique_temp_path("offline-service");
    let cache_path = dir.join("tracker_cache.json");

    {
        let service = TrackerService::offline_only(cache_path.clone());
        let calendar = service.fetch_calendar().expect("demo calendar fallback");
        assert!(!calendar.is_empty());

        let schedule = service.fetch_schedule().expect("demo schedule fallback");
        assert!(!schedule.is_empty());

        let watching = service
            .list_collection(Some(CollectionStatus::Watching))
            .expect("demo watching");
        assert!(!watching.is_empty());
        let frieren_id = watching[0].id;
        let initial_watched = watching[0].watched_episodes;

        // Offline search works against demo catalog.
        let search = service
            .search_subjects("芙莉莲", 10, 0)
            .expect("offline search");
        assert!(search.items.iter().any(|s| s.id == frieren_id));

        // Check in next unwatched episode (+1 点格子).
        let checked_ep = service
            .check_in_next_episode(frieren_id)
            .expect("check in")
            .expect("should find unwatched ep");
        assert_eq!(checked_ep.status, EpisodeStatus::Watched);

        let updated = service.fetch_subject(frieren_id).expect("updated subject");
        assert_eq!(updated.watched_episodes, initial_watched + 1);

        // Update collection status.
        service
            .set_collection_status(frieren_id, CollectionStatus::Done)
            .expect("set done");
        let after_done = service.fetch_subject(frieren_id).expect("after done");
        assert_eq!(after_done.collection, Some(CollectionStatus::Done));
    }

    // Reopen from disk cache and verify check-in + collection status survived restart!
    {
        let reloaded = TrackerService::offline_only(cache_path.clone());
        let frieren = reloaded.fetch_subject(400_602).expect("reloaded frieren");
        assert_eq!(frieren.collection, Some(CollectionStatus::Done));
        assert_eq!(frieren.watched_episodes, 8); // demo starts with 7 watched -> +1 = 8
        assert!(cache_path.exists());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        let n = stream.read(&mut chunk).expect("read headers");
        assert!(n > 0, "unexpected EOF before headers");
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let header_str = String::from_utf8_lossy(&raw[..header_end]);
    let content_len: usize = header_str
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while raw.len() < header_end + content_len {
        let n = stream.read(&mut chunk).expect("read body");
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&raw).into_owned()
}

#[test]
fn bangumi_client_sends_user_agent_bearer_and_handles_endpoints_over_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        // Handle 7 sequential requests from this test.
        for _ in 0..7 {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            let first_line = req.lines().next().unwrap_or("");
            let lower = req.to_ascii_lowercase();

            assert!(
                req.contains(DEFAULT_USER_AGENT),
                "missing Anineko User-Agent in request: {req}"
            );
            assert!(
                lower.contains("authorization: bearer test-pat-token"),
                "missing Bearer header in request: {req}"
            );

            let (status, body) = if first_line.starts_with("GET /calendar ") {
                ("200 OK", CALENDAR_FIXTURE)
            } else if first_line.starts_with("POST /v0/search/subjects") {
                ("200 OK", SEARCH_FIXTURE)
            } else if first_line.starts_with("GET /v0/subjects/400602 ") {
                ("200 OK", SUBJECT_DETAIL_FIXTURE)
            } else if first_line.starts_with("GET /v0/episodes?subject_id=400602") {
                ("200 OK", EPISODES_FIXTURE)
            } else if first_line.starts_with("GET /v0/users/sena_nana/collections?") {
                ("200 OK", USER_COLLECTIONS_FIXTURE)
            } else if first_line.starts_with("POST /v0/users/-/collections/400602 ") {
                assert!(
                    req.contains("\"type\":3"),
                    "expected Watching type=3: {req}"
                );
                ("202 Accepted", "")
            } else if first_line.starts_with("PUT /v0/users/-/collections/-/episodes/1200001 ") {
                assert!(req.contains("\"type\":2"), "expected Watched type=2: {req}");
                ("204 No Content", "")
            } else {
                ("404 Not Found", "{}")
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write response");
        }
    });

    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        user_agent: DEFAULT_USER_AGENT.to_owned(),
        access_token: Some("test-pat-token".to_owned()),
        timeout: Duration::from_secs(5),
        proxy_url: None,
    });

    let cal = client.fetch_calendar().expect("calendar");
    assert_eq!(cal.len(), 2);

    let search = client
        .search_subjects(
            &SearchSubjectsRequest::anime("芙莉莲").with_sort(SearchSort::Score),
            20,
            0,
        )
        .expect("search");
    assert_eq!(search.items[0].id, 400602);

    let sub = client.fetch_subject(400602).expect("subject");
    assert_eq!(sub.studio.as_deref(), Some("MADHOUSE"));

    let eps = client.fetch_episodes(400602, 100, 0).expect("episodes");
    assert_eq!(eps.len(), 3);

    let colls = client
        .fetch_user_collections("sena_nana", Some(CollectionStatus::Watching), 50, 0)
        .expect("user collections");
    assert_eq!(colls.len(), 2);

    client
        .update_collection(
            400602,
            &CollectionUpdateRequest::status(CollectionStatus::Watching),
        )
        .expect("post collection");

    client
        .update_episode_collection(1200001, EpisodeCollectionType::Watched)
        .expect("put episode");

    handle.join().expect("server thread finished");

    // Unauthenticated client rejects write endpoints immediately without touching network.
    let unauth = BangumiClient::with_token(None);
    assert!(matches!(
        unauth.update_episode_collection(1200001, EpisodeCollectionType::Watched),
        Err(TrackerError::Unauthorized)
    ));
}

#[test]
fn service_caches_live_fetch_and_survives_network_outage() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{CALENDAR_FIXTURE}",
            CALENDAR_FIXTURE.len()
        );
        stream.write_all(resp.as_bytes()).expect("write");
    });

    let dir = unique_temp_path("live-fallback");
    let cache_path = dir.join("tracker_cache.json");
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(2),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(
        client,
        cache_path.clone(),
        Arc::new(MemoryTokenStore::default()),
    );

    let live_cal = service.fetch_calendar().expect("live calendar");
    assert_eq!(live_cal.len(), 2);
    handle.join().expect("server done");

    // Server is now shut down; next call gracefully serves from local cache!
    let cached_cal = service.fetch_calendar().expect("cached fallback");
    assert_eq!(cached_cal, live_cal);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn service_connect_and_disconnect_persist_token_and_account() {
    let dir = unique_temp_path("connect-disconnect");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());

    let service = TrackerService::new(
        BangumiClient::default(),
        cache_path.clone(),
        token_store.clone(),
    );
    service.set_offline_mode(true);
    assert!(!service.is_authenticated());

    let cfg = service
        .connect_with_token(StoredToken::from_access_token("pat-demo-42").with_username("neko"))
        .expect("connect");
    assert!(cfg.connected);
    assert_eq!(cfg.username.as_deref(), Some("neko"));
    assert!(service.is_authenticated());
    assert!(token_store.load().expect("stored").is_some());

    service.disconnect().expect("disconnect");
    assert!(!service.is_authenticated());
    assert!(!service.account_config().connected);
    assert!(token_store.load().expect("cleared").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serializes_seasonal_tag_and_sort_search_request_json() {
    let req = SearchSubjectsRequest::for_season(2026, 4, BangumiSort::Heat)
        .with_tags(["奇幻", "冒险"])
        .with_meta_tags(["TV"]);
    let json: serde_json::Value = serde_json::to_value(&req).expect("serialize request");

    assert_eq!(json["keyword"], "");
    assert_eq!(json["sort"], "heat");
    assert_eq!(json["filter"]["type"], serde_json::json!([2]));
    assert_eq!(
        json["filter"]["air_date"],
        serde_json::json!([">=2026-10-01", "<2027-01-01"])
    );
    assert_eq!(json["filter"]["tag"], serde_json::json!(["奇幻", "冒险"]));
    assert_eq!(json["filter"]["meta_tags"], serde_json::json!(["TV"]));

    // Omitting optional filter arrays keeps wire JSON compact.
    let plain = SearchSubjectsRequest::anime("芙莉莲").with_sort(BangumiSort::Score);
    let plain_json: serde_json::Value = serde_json::to_value(&plain).expect("serialize plain");
    assert_eq!(plain_json["sort"], "score");
    assert!(plain_json["filter"].get("air_date").is_none());
    assert!(plain_json["filter"].get("tag").is_none());
    assert!(plain_json["filter"].get("meta_tags").is_none());

    // Bounds helpers & local matcher.
    let q1 = season_air_date_bounds(2026, 1).expect("Q1 bounds");
    assert_eq!(q1, vec![">=2026-01-01", "<2026-04-01"]);
    assert!(matches_air_date_bounds("2026-01-10", &q1));
    assert!(!matches_air_date_bounds("2026-04-01", &q1));

    let yr = year_air_date_bounds(2025);
    assert!(matches_air_date_bounds("2025-10-02", &yr));
    assert!(!matches_air_date_bounds("2026-01-01", &yr));
}

#[test]
fn parses_search_response_tags_meta_tags_and_air_date() {
    let payload = r#"{
      "data": [
        {
          "id": 512345,
          "name": "テストアニメ",
          "name_cn": "测试异世界番",
          "summary": "秋季奇幻冒险新番。",
          "date": "2026-10-02",
          "images": {
            "large": "https://lain.bgm.tv/pic/cover/l/test.jpg",
            "common": "https://lain.bgm.tv/r/400/pic/cover/l/test.jpg"
          },
          "score": 8.7,
          "rank": 19,
          "eps": 12,
          "tags": [
            { "name": "奇幻", "count": 4200 },
            { "name": "治愈", "count": 5100 }
          ],
          "meta_tags": ["TV", "奇幻", "冒险"]
        }
      ],
      "total": 1,
      "limit": 25,
      "offset": 0
    }"#;

    let res = parse_search_response_json(payload).expect("parse search response");
    assert_eq!(res.items.len(), 1);
    let sub = &res.items[0];
    assert_eq!(sub.air_date, "2026-10-02");
    assert_eq!(sub.score, 8.7);
    assert_eq!(sub.rank, Some(19));
    assert_eq!(
        sub.cover_url(),
        "https://lain.bgm.tv/r/400/pic/cover/l/test.jpg"
    );
    // Count-sorted tags followed by deduplicated meta_tags.
    assert_eq!(sub.tags, vec!["治愈", "奇幻", "TV", "冒险"]);
}

#[test]
fn client_fetch_season_sends_air_date_filter_over_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let req = read_http_request(&mut stream);
        assert!(
            req.starts_with("POST /v0/search/subjects"),
            "unexpected path: {req}"
        );
        assert!(
            req.contains("\">=2023-07-01\"") && req.contains("\"<2023-10-01\""),
            "missing seasonal air_date bounds: {req}"
        );
        assert!(
            req.contains("\"sort\":\"rank\""),
            "missing rank sort: {req}"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{SEARCH_FIXTURE}",
            SEARCH_FIXTURE.len()
        );
        stream.write_all(resp.as_bytes()).expect("write");
    });

    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(5),
        ..BangumiClientConfig::default()
    });

    let items = client
        .fetch_season(2023, 3, BangumiSort::Rank, 25)
        .expect("fetch_season");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, 400602);
    handle.join().expect("server thread finished");
}

#[cfg(windows)]
#[test]
fn windows_credential_store_round_trip() {
    use anineko_tracker::WindowsCredentialStore;

    let target = format!(
        "Anineko/TestToken-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let store = WindowsCredentialStore::new(&target);
    let token = StoredToken::from_access_token("win-cred-secret").with_username("test_user");

    let save_res = store.save(&token);
    if let Ok(()) = save_res {
        let loaded = store.load().expect("load from credential manager");
        assert_eq!(loaded, Some(token));
        store.delete().expect("delete from credential manager");
        assert!(store.load().expect("deleted").is_none());
    }
}

fn build_collections_page_json(start_id: u64, count: usize, total: u32, offset: usize) -> String {
    let entries: Vec<String> = (0..count)
        .map(|i| {
            let id = start_id + i as u64;
            let status_type = if i % 2 == 0 { 3 } else { 1 };
            format!(
                r#"{{"subject_id":{id},"subject_type":2,"type":{status_type},"ep_status":2,"subject":{{"id":{id},"name":"Anime {id}","name_cn":"番剧 {id}","short_summary":"简介 {id}","date":"2025-04-01","eps":12,"score":8.1}}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"data":[{}],"total":{total},"limit":50,"offset":{offset}}}"#,
        entries.join(",")
    )
}

#[test]
fn strict_connect_rejects_empty_and_401_without_persisting_token() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let req = read_http_request(&mut stream);
        assert!(req.starts_with("GET /v0/me "), "unexpected request: {req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer invalid-token"),
            "missing bearer header: {req}"
        );
        let body = r#"{"title":"Unauthorized","description":"Invalid token"}"#;
        let resp = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(resp.as_bytes()).expect("write 401");
    });

    let dir = unique_temp_path("strict-connect-401");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(5),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, token_store.clone());

    // Whitespace-only token is rejected immediately without network.
    assert!(matches!(
        service.connect_with_token(StoredToken::from_access_token("   ")),
        Err(TrackerError::InvalidRequest(_))
    ));
    assert!(!service.is_authenticated());
    assert!(token_store.load().expect("load").is_none());

    // 401 from /v0/me must fail cleanly and NOT persist token or set connected = true.
    let err = service
        .connect_with_token(StoredToken::from_access_token("invalid-token"))
        .expect_err("invalid token must fail");
    assert!(matches!(err, TrackerError::Unauthorized));
    assert!(!service.is_authenticated());
    assert!(!service.account_config().connected);
    assert!(token_store.load().expect("token not stored").is_none());

    // Online unauthenticated list_collection must NOT leak synthetic demo items.
    let colls = service.list_collection(None).expect("unauth list");
    assert!(colls.is_empty());
    assert!(matches!(
        service.sync_user_collections(),
        Err(TrackerError::Unauthorized)
    ));

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn connect_and_restore_saved_session_hydrates_profile_and_handles_revocation() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        // Request 1: connect_with_token -> 200 /v0/me
        // Request 2: restore_saved_session -> 200 /v0/me
        // Request 3: restore_saved_session (revoked) -> 401 /v0/me
        for idx in 0..3 {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            assert!(
                req.starts_with("GET /v0/me "),
                "unexpected req #{idx}: {req}"
            );
            let (status, body) = if idx < 2 {
                ("200 OK", USER_PROFILE_FIXTURE)
            } else {
                ("401 Unauthorized", r#"{"title":"Unauthorized"}"#)
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }
    });

    let dir = unique_temp_path("restore-session");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    let mk_service = |store: Arc<MemoryTokenStore>| {
        let client = BangumiClient::new(BangumiClientConfig {
            api_base: format!("http://{addr}"),
            timeout: Duration::from_secs(5),
            ..BangumiClientConfig::default()
        });
        TrackerService::new(client, cache_path.clone(), store)
    };

    // Empty store -> restore returns Ok(None) and disconnected account.
    let service = mk_service(token_store.clone());
    assert_eq!(
        service.restore_saved_session().expect("empty restore"),
        None
    );
    assert!(!service.account_config().connected);

    // Valid token -> verified via /v0/me, persisted with resolved username.
    let connected = service
        .connect_with_token(StoredToken::from_access_token("valid-pat-token"))
        .expect("connect valid");
    assert!(connected.connected);
    assert_eq!(connected.user_id, Some(88421));
    assert_eq!(connected.username.as_deref(), Some("sena_nana"));
    assert_eq!(connected.nickname.as_deref(), Some("Sena"));
    assert_eq!(
        token_store.load().expect("load").and_then(|t| t.username),
        Some("sena_nana".to_owned())
    );

    // Simulated restart: restore_saved_session refreshes profile from /v0/me.
    let restored_svc = mk_service(token_store.clone());
    let restored = restored_svc
        .restore_saved_session()
        .expect("restore ok")
        .expect("should return account");
    assert!(restored.connected);
    assert_eq!(restored.username.as_deref(), Some("sena_nana"));
    assert_eq!(restored.nickname.as_deref(), Some("Sena"));

    // Revoked token -> restore disconnects cleanly, deletes token, returns Unauthorized.
    let err = restored_svc
        .restore_saved_session()
        .expect_err("revoked token must error");
    assert!(matches!(err, TrackerError::Unauthorized));
    assert!(!restored_svc.is_authenticated());
    assert!(!restored_svc.account_config().connected);
    assert!(token_store.load().expect("cleared after 401").is_none());

    handle.join().expect("server thread finished");

    // Server is now shut down: re-seed token + cache and verify transient network error retains cache.
    token_store
        .save(&StoredToken::from_access_token("offline-cached-pat").with_username("sena_nana"))
        .expect("seed token");
    let offline_svc = mk_service(token_store.clone());
    let retained = offline_svc
        .restore_saved_session()
        .expect("transient outage should keep session")
        .expect("cached account retained");
    assert!(retained.connected);
    assert_eq!(retained.username.as_deref(), Some("sena_nana"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paginated_collections_sync_flushes_pending_and_disconnect_clears_stale_flags() {
    let page1 = build_collections_page_json(1000, 50, 62, 0);
    let page2 = build_collections_page_json(1050, 12, 62, 50);

    // Verify pure page parser directly too.
    let parsed_p1 = parse_user_collections_page_json(&page1).expect("parse page1");
    assert_eq!(parsed_p1.items.len(), 50);
    assert_eq!(parsed_p1.total, 62);
    assert_eq!(parsed_p1.offset, 0);

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        // Expect 5 requests:
        // 1. GET /v0/me (connect_with_token)
        // 2. POST /v0/users/-/collections/1000 (flush_pending_updates during sync)
        // 3. GET /v0/users/sena_nana/collections?...limit=50&offset=0
        // 4. GET /v0/users/sena_nana/collections?...limit=50&offset=50
        // 5. GET /v0/users/sena_nana/collections?...limit=50&offset=0 (second sync where item 1000 was removed!)
        let mut saw_pending_post = false;
        let mut saw_offset_0 = false;
        let mut saw_offset_50 = false;
        let mut sync_pass = 0u32;

        for _ in 0..5 {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            let first_line = req.lines().next().unwrap_or("");

            let (status, body) = if first_line.starts_with("GET /v0/me ") {
                ("200 OK", USER_PROFILE_FIXTURE.to_owned())
            } else if first_line.starts_with("POST /v0/users/-/collections/1000 ") {
                saw_pending_post = true;
                ("202 Accepted", String::new())
            } else if first_line.starts_with("GET /v0/users/sena_nana/collections?")
                && first_line.contains("offset=0")
            {
                saw_offset_0 = true;
                sync_pass += 1;
                if sync_pass == 1 {
                    ("200 OK", page1.clone())
                } else {
                    // Second sync only returns 1 item (id 1050), simulating removal of id 1000 on Bangumi.
                    ("200 OK", build_collections_page_json(1050, 1, 1, 0))
                }
            } else if first_line.starts_with("GET /v0/users/sena_nana/collections?")
                && first_line.contains("offset=50")
            {
                saw_offset_50 = true;
                ("200 OK", page2.clone())
            } else {
                panic!("unexpected request: {first_line}");
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }

        assert!(saw_pending_post, "expected pending collection POST flush");
        assert!(saw_offset_0, "expected page 1 (offset=0)");
        assert!(saw_offset_50, "expected page 2 (offset=50)");
    });

    let dir = unique_temp_path("paginated-sync");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(5),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, token_store.clone());

    service
        .connect_with_token(StoredToken::from_access_token("pat-sync-token"))
        .expect("connect");

    // Queue an offline collection update on subject 1000 (seeded via offline mode so it enters pending map).
    {
        let mut snap = service.cache_snapshot();
        snap.subjects.insert(
            1000,
            parse_subject_json(SUBJECT_DETAIL_FIXTURE).expect("seed"),
        );
        snap.subjects.get_mut(&1000).expect("seeded").id = 1000;
        snap.pending_collection_updates
            .insert(1000, CollectionStatus::Done);
        snap.save_atomic(service.cache_path()).expect("save seed");
        service.reload_cache().expect("reload seed");
    }

    // First sync flushes pending POST and fetches all 62 items across 2 pages (offset=0 & offset=50).
    let synced = service.sync_user_collections().expect("first sync");
    assert_eq!(synced.len(), 62);
    assert!(
        service
            .cache_snapshot()
            .pending_collection_updates
            .is_empty()
    );
    assert!(
        service
            .cache_snapshot()
            .subjects
            .get(&1000)
            .and_then(|s| s.collection)
            .is_some()
    );
    assert!(
        service
            .cache_snapshot()
            .subjects
            .get(&1061)
            .and_then(|s| s.collection)
            .is_some()
    );

    // Second sync: subject 1000 removed on Bangumi -> stale collection flag MUST be cleared!
    let synced2 = service.sync_user_collections().expect("second sync");
    assert_eq!(synced2.len(), 1);
    assert_eq!(synced2[0].id, 1050);
    assert_eq!(
        service
            .cache_snapshot()
            .subjects
            .get(&1000)
            .and_then(|s| s.collection),
        None
    );
    assert!(
        service
            .cache_snapshot()
            .subjects
            .get(&1050)
            .and_then(|s| s.collection)
            .is_some()
    );

    // Disconnect must clear token, account, collection flags, and pending updates.
    service.disconnect().expect("disconnect");
    assert!(!service.is_authenticated());
    assert!(token_store.load().expect("cleared").is_none());
    let snap = service.cache_snapshot();
    assert!(!snap.account.connected);
    assert!(snap.subjects.values().all(|s| s.collection.is_none()));
    assert!(snap.pending_collection_updates.is_empty());
    assert!(snap.pending_episode_updates.is_empty());

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn oauth_loopback_session_validates_state_ignores_favicon_and_handles_cancel() {
    // 1. Happy path: browser hits /favicon.ico first, then /oauth/callback?code=...&state=...
    let session = OAuthLoopbackSession::bind_ephemeral().expect("bind ephemeral");
    let auth_url = session.authorize_url("bgm-app-id").expect("authorize url");
    assert!(auth_url.contains("client_id=bgm-app-id"));
    assert!(auth_url.contains("response_type=code"));
    assert!(auth_url.contains(&format!("state={}", session.state())));
    let port = session.port();
    let expected_state = session.state().to_owned();
    let cancel = Arc::new(AtomicBool::new(false));

    let client_thread = thread::spawn(move || {
        // First request: /favicon.ico -> should receive 404 and keep session listening.
        let mut fav = TcpStream::connect(("127.0.0.1", port)).expect("connect favicon");
        fav.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .expect("write favicon");
        let mut fav_resp = String::new();
        fav.read_to_string(&mut fav_resp)
            .expect("read favicon resp");
        assert!(fav_resp.starts_with("HTTP/1.1 404"));

        // Second request: valid OAuth callback.
        let mut cb = TcpStream::connect(("127.0.0.1", port)).expect("connect callback");
        let req = format!(
            "GET /oauth/callback?code=auth-code-999&state={expected_state} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        );
        cb.write_all(req.as_bytes()).expect("write callback");
        let mut cb_resp = String::new();
        cb.read_to_string(&mut cb_resp).expect("read callback resp");
        assert!(cb_resp.starts_with("HTTP/1.1 200 OK"), "resp: {cb_resp}");
        assert!(
            cb_resp.contains("授权成功，可返回 Anineko"),
            "missing Chinese success HTML: {cb_resp}"
        );
    });

    let code = session
        .wait_for_code(Duration::from_secs(5), &cancel)
        .expect("receive code");
    assert_eq!(code, "auth-code-999");
    client_thread.join().expect("client thread finished");

    // 2. Mismatched CSRF state must be rejected with 400 + InvalidRequest.
    let bad_session = OAuthLoopbackSession::bind_ephemeral().expect("bind bad state");
    let bad_port = bad_session.port();
    let bad_thread = thread::spawn(move || {
        let mut cb = TcpStream::connect(("127.0.0.1", bad_port)).expect("connect bad");
        cb.write_all(
            b"GET /oauth/callback?code=stolen&state=wrong-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .expect("write bad");
        let mut resp = String::new();
        cb.read_to_string(&mut resp).expect("read bad resp");
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request"), "resp: {resp}");
    });
    let bad_err = bad_session
        .wait_for_code(Duration::from_secs(5), &cancel)
        .expect_err("mismatched state must fail");
    assert!(matches!(bad_err, TrackerError::InvalidRequest(_)));
    bad_thread.join().expect("bad thread finished");

    // 3. Cancellation via AtomicBool exits promptly.
    let cancel_session = OAuthLoopbackSession::bind_ephemeral().expect("bind cancel");
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&cancel_flag);
    let cancel_thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        trigger.store(true, Ordering::Relaxed);
    });
    let cancel_err = cancel_session
        .wait_for_code(Duration::from_secs(5), &cancel_flag)
        .expect_err("cancelled session must return error");
    assert!(matches!(cancel_err, TrackerError::InvalidRequest(_)));
    cancel_thread.join().expect("cancel thread finished");
}

#[test]
fn oauth_code_exchange_and_refresh_token_over_loopback() {
    let token_payload = r#"{
      "access_token": "oauth-access-1",
      "token_type": "Bearer",
      "expires_in": 604800,
      "refresh_token": "oauth-refresh-1",
      "user_id": 88421
    }"#;
    let refreshed_payload = r#"{
      "access_token": "oauth-access-2",
      "token_type": "Bearer",
      "expires_in": 604800,
      "refresh_token": "oauth-refresh-2",
      "user_id": 88421
    }"#;

    let parsed = parse_oauth_token_response_json(token_payload).expect("parse oauth json");
    assert_eq!(parsed.access_token, "oauth-access-1");
    assert_eq!(parsed.user_id, Some(88421));

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        // Request 1: POST /oauth/access_token (authorization_code)
        // Request 2: GET /v0/me (verify exchanged token)
        // Request 3: POST /oauth/access_token (refresh_token)
        // Request 4: GET /v0/me (verify refreshed token)
        for idx in 0..4 {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            let first_line = req.lines().next().unwrap_or("");
            let (status, body) = match idx {
                0 => {
                    assert!(
                        first_line.starts_with("POST /oauth/access_token "),
                        "req 0: {first_line}"
                    );
                    assert!(
                        req.contains("\"grant_type\":\"authorization_code\""),
                        "req 0: {req}"
                    );
                    assert!(
                        req.contains("\"client_id\":\"bgm-client-1\""),
                        "req 0: {req}"
                    );
                    assert!(
                        req.contains("\"client_secret\":\"secret-xyz\""),
                        "req 0: {req}"
                    );
                    assert!(req.contains("\"code\":\"code-abc\""), "req 0: {req}");
                    ("200 OK", token_payload)
                }
                1 => {
                    assert!(first_line.starts_with("GET /v0/me "), "req 1: {first_line}");
                    assert!(
                        req.to_ascii_lowercase()
                            .contains("authorization: bearer oauth-access-1"),
                        "req 1: {req}"
                    );
                    ("200 OK", USER_PROFILE_FIXTURE)
                }
                2 => {
                    assert!(
                        first_line.starts_with("POST /oauth/access_token "),
                        "req 2: {first_line}"
                    );
                    assert!(
                        req.contains("\"grant_type\":\"refresh_token\""),
                        "req 2: {req}"
                    );
                    assert!(
                        req.contains("\"refresh_token\":\"oauth-refresh-1\""),
                        "req 2: {req}"
                    );
                    ("200 OK", refreshed_payload)
                }
                3 => {
                    assert!(first_line.starts_with("GET /v0/me "), "req 3: {first_line}");
                    assert!(
                        req.to_ascii_lowercase()
                            .contains("authorization: bearer oauth-access-2"),
                        "req 3: {req}"
                    );
                    ("200 OK", USER_PROFILE_FIXTURE)
                }
                _ => unreachable!(),
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }
    });

    let dir = unique_temp_path("oauth-exchange");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    let base = format!("http://{addr}");
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: base.clone(),
        timeout: Duration::from_secs(5),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, token_store.clone());

    let oauth = OAuthConfig {
        client_id: "bgm-client-1".to_owned(),
        redirect_uri: "http://127.0.0.1:48123/oauth/callback".to_owned(),
        oauth_base: base,
    };

    let account = service
        .connect_with_oauth_code(&oauth, "secret-xyz", "code-abc")
        .expect("oauth connect");
    assert!(account.connected);
    assert_eq!(account.username.as_deref(), Some("sena_nana"));
    let stored1 = token_store.load().expect("load 1").expect("stored 1");
    assert_eq!(stored1.access_token, "oauth-access-1");
    assert_eq!(stored1.refresh_token.as_deref(), Some("oauth-refresh-1"));
    assert!(stored1.expires_at_unix.is_some());

    let refreshed_account = service
        .refresh_oauth_token(&oauth, "secret-xyz")
        .expect("oauth refresh");
    assert!(refreshed_account.connected);
    let stored2 = token_store.load().expect("load 2").expect("stored 2");
    assert_eq!(stored2.access_token, "oauth-access-2");
    assert_eq!(stored2.refresh_token.as_deref(), Some("oauth-refresh-2"));

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn debounced_cache_coalesces_rapid_fetches_and_flushes_on_demand_and_drop() {
    use anineko_tracker::TrackerCache;

    let subject_512345 = r#"{
      "id": 512345,
      "type": 2,
      "name": "Coalesced One",
      "name_cn": "合并测试一",
      "summary": "Debounced read #1",
      "date": "2026-04-01",
      "eps": 12,
      "rating": { "rank": 50, "total": 1000, "score": 8.2 }
    }"#;
    let search_512346 = r#"{
      "data": [
        {
          "id": 512346,
          "name": "Coalesced Two",
          "name_cn": "合并测试二",
          "summary": "Debounced read #2",
          "date": "2026-04-02",
          "score": 8.5,
          "eps": 12
        }
      ],
      "total": 1,
      "limit": 10,
      "offset": 0
    }"#;
    let subject_512347 = r#"{
      "id": 512347,
      "type": 2,
      "name": "Drop Flushed",
      "name_cn": "退出落盘测试",
      "summary": "Flushed on Drop",
      "date": "2026-04-03",
      "eps": 12,
      "rating": { "rank": 60, "total": 900, "score": 8.0 }
    }"#;
    let empty_eps = r#"{"data":[],"total":0,"limit":100,"offset":0}"#;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        // The calendar, one search, and for each of the two subjects its detail, episodes,
        // specials and related subjects.
        for _ in 0..10 {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            let first_line = req.lines().next().unwrap_or("");
            let (status, body) = if first_line.starts_with("GET /calendar ") {
                ("200 OK", CALENDAR_FIXTURE)
            } else if first_line.starts_with("GET /v0/subjects/512345 ") {
                ("200 OK", subject_512345)
            } else if first_line.starts_with("GET /v0/subjects/512347 ") {
                ("200 OK", subject_512347)
            } else if first_line.contains("/subjects HTTP") && first_line.starts_with("GET ") {
                ("200 OK", "[]")
            } else if first_line.starts_with("GET /v0/episodes?") {
                ("200 OK", empty_eps)
            } else if first_line.starts_with("POST /v0/search/subjects") {
                ("200 OK", search_512346)
            } else {
                panic!("unexpected request: {first_line}");
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }
    });

    let dir = unique_temp_path("debounce-cache");
    let cache_path = dir.join("tracker_cache.json");
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(5),
        ..BangumiClientConfig::default()
    });

    {
        let service = TrackerService::new(
            client,
            cache_path.clone(),
            Arc::new(MemoryTokenStore::default()),
        );

        // Clean cache initially -> flush_cache_if_dirty returns false.
        assert!(!service.flush_cache_if_dirty().expect("clean flush"));

        // First live read (last_disk_save == None) persists immediately.
        let cal = service.fetch_calendar().expect("fetch calendar");
        assert_eq!(cal.len(), 2);
        let disk_after_first = TrackerCache::load_or_default(&cache_path);
        assert!(disk_after_first.subjects.contains_key(&400_602));
        assert!(!service.flush_cache_if_dirty().expect("already saved"));

        // Rapid consecutive reads within the 1500ms debounce window stay dirty in memory
        // and coalesce instead of writing full JSON on every fetch.
        let sub1 = service.fetch_subject(512_345).expect("fetch subject 1");
        assert_eq!(sub1.id, 512_345);
        let search = service
            .search_subjects("合并", 10, 0)
            .expect("search coalesced");
        assert_eq!(search.items[0].id, 512_346);

        let mem_snap = service.cache_snapshot();
        assert!(mem_snap.subjects.contains_key(&512_345));
        assert!(mem_snap.subjects.contains_key(&512_346));

        let disk_before_flush = TrackerCache::load_or_default(&cache_path);
        assert!(
            !disk_before_flush.subjects.contains_key(&512_345),
            "rapid read #1 must be debounced rather than written immediately"
        );
        assert!(
            !disk_before_flush.subjects.contains_key(&512_346),
            "rapid read #2 must be debounced rather than written immediately"
        );

        // Explicit flush writes both coalesced reads in one atomic write and clears dirty flag.
        assert!(
            service.flush_cache_if_dirty().expect("flush dirty cache"),
            "dirty cache must flush"
        );
        assert!(
            !service.flush_cache_if_dirty().expect("second flush clean"),
            "clean cache must be a no-op"
        );
        let disk_after_flush = TrackerCache::load_or_default(&cache_path);
        assert!(disk_after_flush.subjects.contains_key(&512_345));
        assert!(disk_after_flush.subjects.contains_key(&512_346));

        // Another rapid read within the debounce window is NOT on disk yet,
        // and MUST be flushed automatically when TrackerService drops.
        let sub3 = service.fetch_subject(512_347).expect("fetch subject 3");
        assert_eq!(sub3.id, 512_347);
        let disk_before_drop = TrackerCache::load_or_default(&cache_path);
        assert!(!disk_before_drop.subjects.contains_key(&512_347));
    }

    // After TrackerService drops, Drop::drop must have flushed 512_347 to disk.
    let disk_after_drop = TrackerCache::load_or_default(&cache_path);
    assert!(
        disk_after_drop.subjects.contains_key(&512_347),
        "Drop must flush dirty cache so no data is lost on exit"
    );

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn online_service_with_empty_cache_never_leaks_demo_catalog() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
    let addr = listener.local_addr().expect("addr");
    drop(listener); // Unreachable loopback port simulating offline/network error.

    let dir = unique_temp_path("online-no-demo-leak");
    let cache_path = dir.join("tracker_cache.json");
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_millis(300),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, Arc::new(MemoryTokenStore::default()));

    assert!(service.fetch_calendar().expect("calendar").is_empty());
    assert!(service.fetch_schedule().expect("schedule").is_empty());
    assert!(service.fetch_trending(10).expect("trending").is_empty());
    assert!(matches!(
        service.search_subjects("芙莉莲", 10, 0),
        Err(TrackerError::Network(_))
    ));
    assert!(matches!(
        service.fetch_subject(400_602),
        Err(TrackerError::NotFound(400_602))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_episode_checkin_promotes_watching_and_sync_preserves_pending_updates() {
    let dir = unique_temp_path("offline-checkin-overlay");
    let cache_path = dir.join("tracker_cache.json");
    let mut sub = parse_subject_json(SUBJECT_DETAIL_FIXTURE).expect("fixture subject");
    sub.episodes = parse_episodes_json(EPISODES_FIXTURE).expect("fixture episodes");
    let subject_id = sub.id;
    let target_ep_id = sub.episodes[0].id;
    sub.collection = None;
    for ep in &mut sub.episodes {
        ep.status = EpisodeStatus::Unwatched;
    }
    sub.watched_episodes = 0;

    // Seed offline logged-in account & subject into tracker_cache.json
    let token_store = Arc::new(MemoryTokenStore::default());
    token_store
        .save(&StoredToken {
            access_token: "tok-offline".into(),
            refresh_token: None,
            expires_at_unix: None,
            username: Some("demo_user".into()),
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
        })
        .expect("save token");

    let dead_listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
    let dead_addr = dead_listener.local_addr().expect("addr");
    drop(dead_listener);

    let seed_client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{dead_addr}"),
        timeout: Duration::from_millis(250),
        ..BangumiClientConfig::default()
    });
    let offline_service = TrackerService::new(seed_client, cache_path.clone(), token_store.clone());
    offline_service.cache_subject_if_missing(sub);
    offline_service
        .set_episode_status(subject_id, target_ep_id, EpisodeStatus::Watched)
        .expect("offline check-in succeeds");

    let snap = offline_service.cache_snapshot();
    assert_eq!(
        snap.pending_episode_updates.get(&target_ep_id),
        Some(&EpisodeStatus::Watched)
    );
    assert_eq!(
        snap.pending_collection_updates.get(&subject_id),
        Some(&CollectionStatus::Watching),
        "auto-promoted Watching collection status must enter pending_collection_updates"
    );

    // Also test logged-out cached_startup_state strips cloud collection but retains public catalog.
    let logged_out_service = TrackerService::new(
        BangumiClient::default(),
        cache_path.clone(),
        Arc::new(MemoryTokenStore::default()),
    );
    let (acc, subjects, _) = logged_out_service
        .cached_startup_state()
        .expect("cached startup state returned when logged out");
    assert!(!acc.connected);
    assert!(subjects.iter().all(|s| s.collection.is_none()));

    // Now simulate sync where PUT collection / PUT episode fail with 500 (still pending), while
    // GET collections returns empty list: local pending items must NOT be rolled back.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let handle = thread::spawn(move || {
        loop {
            let (mut stream, _) = listener.accept().expect("accept");
            let req = read_http_request(&mut stream);
            let is_list_collections = req.starts_with("GET /v0/users/demo_user/collections");
            let resp = if is_list_collections {
                let body = r#"{"data":[],"total":0,"limit":50,"offset":0}"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            } else {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_owned()
            };
            stream.write_all(resp.as_bytes()).expect("write");
            if is_list_collections {
                break;
            }
        }
    });

    let online_client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_secs(3),
        ..BangumiClientConfig::default()
    });
    let sync_service = TrackerService::new(online_client, cache_path, token_store);
    let _ = sync_service
        .restore_saved_session()
        .expect("network 500 preserves cached session");
    let synced = sync_service
        .sync_user_collections()
        .expect("sync preserves pending overlay on partial flush failure");
    let preserved = synced
        .iter()
        .find(|s| s.id == subject_id)
        .expect("pending subject kept in synced list");
    assert_eq!(preserved.collection, Some(CollectionStatus::Watching));
    assert_eq!(
        preserved
            .episodes
            .iter()
            .find(|e| e.id == target_ep_id)
            .map(|e| e.status),
        Some(EpisodeStatus::Watched)
    );

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restore_saved_session_status_returns_offline_cached_and_cached_collections_is_local_only() {
    let dir = unique_temp_path("offline-session-status");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    token_store
        .save(&StoredToken {
            access_token: "tok-offline".into(),
            refresh_token: None,
            expires_at_unix: None,
            username: Some("demo_user".into()),
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
        })
        .expect("save token");

    let dead_listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
    let dead_addr = dead_listener.local_addr().expect("addr");
    drop(dead_listener);

    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{dead_addr}"),
        timeout: Duration::from_millis(250),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, token_store);
    let mut sub = parse_subject_json(SUBJECT_DETAIL_FIXTURE).expect("fixture subject");
    sub.collection = Some(CollectionStatus::Watching);
    let sid = sub.id;
    service.cache_subject_if_missing(sub);
    {
        let mut snap = service.cache_snapshot();
        snap.subjects.get_mut(&sid).expect("cached").collection = Some(CollectionStatus::Watching);
        snap.save_atomic(service.cache_path()).expect("save seed");
        service.reload_cache().expect("reload seed");
    }

    let status = service
        .restore_saved_session_status()
        .expect("network failure falls back cleanly");
    assert!(
        matches!(status, SessionRestoreOutcome::OfflineCached { ref account, .. } if account.connected),
        "unreachable network should return OfflineCached, got {status:?}"
    );

    let cached = service
        .cached_collections(None)
        .expect("cached_collections is pure local read");
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].id, sid);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn flush_pending_updates_stops_on_first_network_error_and_keeps_remaining_queue() {
    let dir = unique_temp_path("flush-break-network");
    let cache_path = dir.join("tracker_cache.json");
    let token_store = Arc::new(MemoryTokenStore::default());
    token_store
        .save(&StoredToken {
            access_token: "tok-flush".into(),
            refresh_token: None,
            expires_at_unix: None,
            username: Some("demo_user".into()),
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
        })
        .expect("save token");

    // Accept ONLY the first collection update POST (sid 101) with 204, then drop listener so
    // sid 102 immediately encounters a network error and breaks out before episode flushes.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept first");
        let req = read_http_request(&mut stream);
        assert!(
            req.starts_with("POST /v0/users/-/collections/101"),
            "unexpected first request: {req}"
        );
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .expect("write 204");
        drop(listener);
    });

    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        timeout: Duration::from_millis(250),
        ..BangumiClientConfig::default()
    });
    let service = TrackerService::new(client, cache_path, token_store);
    {
        let mut snap = service.cache_snapshot();
        snap.account.connected = true;
        snap.account.username = Some("demo_user".into());
        snap.pending_collection_updates
            .insert(101, CollectionStatus::Watching);
        snap.pending_collection_updates
            .insert(102, CollectionStatus::Done);
        snap.pending_episode_updates
            .insert(9001, EpisodeStatus::Watched);
        snap.save_atomic(service.cache_path()).expect("save seed");
        service.reload_cache().expect("reload seed");
    }

    let flushed = service
        .flush_pending_updates()
        .expect("network break returns Ok(flushed_count)");
    assert_eq!(flushed, 1);

    let after = service.cache_snapshot();
    assert!(!after.pending_collection_updates.contains_key(&101));
    assert_eq!(
        after.pending_collection_updates.get(&102),
        Some(&CollectionStatus::Done)
    );
    assert_eq!(
        after.pending_episode_updates.get(&9001),
        Some(&EpisodeStatus::Watched),
        "remaining episode queue must stay intact without waiting through cascading timeouts"
    );

    handle.join().expect("server thread finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn numbers_specials_apart_and_keeps_related_anime_in_story_order() {
    let related = parse_related_subjects_json(
        r#"[
            {"id":3,"type":2,"name":"C","name_cn":"","relation":"角色出演"},
            {"id":4,"type":1,"name":"Book","relation":"前传"},
            {"id":2,"type":2,"name":"B","name_cn":"第二季","relation":"续集"},
            {"id":1,"type":2,"name":"A","name_cn":"第零季","relation":"前传"}
        ]"#,
    )
    .expect("parse related subjects");
    assert_eq!(related.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2]);

    let body = r#"{"data":[
        {"id":11,"type":1,"sort":1,"name":"OVA 1","airdate":"2026-01-01"},
        {"id":12,"type":1,"sort":2,"name":"OVA 2","airdate":"2026-02-01"}
    ],"total":2,"limit":100,"offset":0}"#;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let request = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("write");
        request
    });
    let client = BangumiClient::new(BangumiClientConfig {
        api_base: format!("http://{addr}"),
        ..BangumiClientConfig::default()
    });
    let specials = client.fetch_specials(7).expect("fetch specials");
    assert!(server.join().expect("server").contains("type=1"));
    assert_eq!(
        specials
            .iter()
            .map(|ep| anineko_core::special_episode_index(ep.number))
            .collect::<Vec<_>>(),
        [Some(1.0), Some(2.0)]
    );
}
