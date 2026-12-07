use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use anineko_core::{AppSettings, MediaSourceItem, SourceProtocol};
use anineko_source::{
    DmhyProvider, MediaSourceProvider, MikanProvider, MockHlsAdapter, OnlineSourceAdapter,
    OnlineSourceProvider, OnlineStreamCandidate, SourceAggregator, SourceError, SourcePreference,
    SourceQuery, evaluate_release_title, parse_dmhy_rss, parse_mikan_rss, rank_source_items,
    score_source_item,
};

const MIKAN_RSS_FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
  <channel>
    <title>Mikan Project - 葬送的芙莉莲</title>
    <link>https://mikanani.me/RSS/Search?searchstr=%E8%8A%99%E8%8E%89%E8%8E%B2</link>
    <description>Mikan Project RSS</description>
    <item>
      <guid isPermaLink="false">[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]</guid>
      <link>https://mikanani.me/Home/Episode/0123456789abcdef0123456789abcdef01234567</link>
      <title>[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]</title>
      <description><![CDATA[[LoliHouse] 葬送的芙莉莲 - 08 (456.2 MB)]]></description>
      <torrent xmlns="https://mikanani.me/0.1/">
        <link>https://mikanani.me/Home/Episode/0123456789abcdef0123456789abcdef01234567</link>
        <contentLength>478360371</contentLength>
        <pubDate>2025-10-18T14:20:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="478360371" url="https://mikanani.me/Download/20251018/0123456789abcdef0123456789abcdef01234567.torrent" />
    </item>
    <item>
      <guid isPermaLink="false">[ANi] 葬送的芙莉莲 - 08 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4</guid>
      <link>https://mikanani.me/Home/Episode/fedcba9876543210fedcba9876543210fedcba98</link>
      <title>[ANi] 葬送的芙莉莲 - 08 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4</title>
      <torrent xmlns="https://mikanani.me/0.1/">
        <link>https://mikanani.me/Home/Episode/fedcba9876543210fedcba9876543210fedcba98</link>
        <contentLength>398458880</contentLength>
        <pubDate>2025-10-18T13:05:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="398458880" url="https://mikanani.me/Download/20251018/fedcba9876543210fedcba9876543210fedcba98.torrent" />
    </item>
    <item>
      <guid isPermaLink="false">【喵萌奶茶屋】★10月新番★[葬送的芙莉莲 / Sousou no Frieren][08v2][1080p][简日双语]</guid>
      <link>https://mikanani.me/Home/Episode/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</link>
      <title>【喵萌奶茶屋】★10月新番★[葬送的芙莉莲 / Sousou no Frieren][08v2][1080p][简日双语]</title>
      <torrent xmlns="https://mikanani.me/0.1/">
        <contentLength>512000000</contentLength>
        <pubDate>2025-10-18T16:00:00.000</pubDate>
      </torrent>
      <enclosure type="application/x-bittorrent" length="512000000" url="https://mikanani.me/Download/20251018/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.torrent" />
    </item>
  </channel>
</rss>"#;

// Note: base32 `AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH` decodes to hex `0123456789abcdef0123456789abcdef01234567`!
const DMHY_RSS_FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0">
  <channel>
    <title>動漫花園資源網</title>
    <link>https://share.dmhy.org</link>
    <item>
      <title><![CDATA[[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]]]></title>
      <link>https://share.dmhy.org/topics/view/680001_LoliHouse_Frieren_08.html</link>
      <pubDate>Sat, 18 Oct 2025 14:22:00 +0800</pubDate>
      <description><![CDATA[<p>文件大小: 456.2 MB</p>]]></description>
      <enclosure url="magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH&amp;dn=Frieren08&amp;tr=http%3A%2F%2Fopen.acgtracker.com%3A1096%2Fannounce" type="application/x-bittorrent" length="0" />
    </item>
    <item>
      <title>[VCB-Studio] Sousou no Frieren [01-12][Ma10p_1080p][BDRip][x265_flac][简繁内封].mkv</title>
      <link>https://share.dmhy.org/topics/view/680099_VCB_Frieren_Batch.html</link>
      <pubDate>Sun, 19 Oct 2025 11:00:00 +0800</pubDate>
      <description><![CDATA[Archive size 8.5 GiB]]></description>
      <enclosure url="magnet:?xt=urn:btih:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB&amp;dn=VCB-Frieren" type="application/x-bittorrent" length="0" />
    </item>
    <item>
      <title>[UnknownSub] Sousou no Frieren - 05 [720p AVC AAC][内嵌字幕].mp4</title>
      <link>https://share.dmhy.org/topics/view/679005_Unknown_05.html</link>
      <pubDate>Sat, 04 Oct 2025 10:00:00 +0800</pubDate>
      <enclosure url="magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc" type="application/x-bittorrent" length="220000000" />
    </item>
  </channel>
</rss>"#;

struct FixtureProvider {
    id: &'static str,
    items: Vec<MediaSourceItem>,
}

impl MediaSourceProvider for FixtureProvider {
    fn provider_id(&self) -> &str {
        self.id
    }

    fn search(&self, _query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        Ok(self.items.clone())
    }
}

struct FailingProvider(&'static str);

impl MediaSourceProvider for FailingProvider {
    fn provider_id(&self) -> &str {
        self.0
    }

    fn search(&self, _query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        Err(SourceError::Network("simulated upstream timeout".into()))
    }
}

fn make_item(title: &str, seeders: Option<u32>) -> MediaSourceItem {
    MediaSourceItem {
        id: title.to_owned(),
        provider: "test".to_owned(),
        title: title.to_owned(),
        protocol: SourceProtocol::BitTorrent,
        uri: format!("magnet:?xt=urn:btih:{:040x}", title.len()),
        info_hash: None,
        fansub_group: None,
        episode: None,
        resolution: None,
        video_codec: None,
        subtitle_tags: Vec::new(),
        file_size_bytes: Some(450_000_000),
        seeders,
        leechers: None,
        published_at: None,
        quality_score: 0,
        score_reasons: Vec::new(),
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: None,
        tags: Vec::new(),
    }
}

#[test]
fn parses_mikan_rss_fixture_with_hashes_sizes_and_metadata() {
    let items = parse_mikan_rss(MIKAN_RSS_FIXTURE).expect("parse mikan");
    assert_eq!(items.len(), 3);

    let loli = &items[0];
    assert_eq!(loli.provider, "mikan");
    assert_eq!(loli.protocol, SourceProtocol::BitTorrent);
    assert_eq!(
        loli.info_hash.as_deref(),
        Some("0123456789abcdef0123456789abcdef01234567")
    );
    assert_eq!(loli.file_size_bytes, Some(478_360_371));
    assert_eq!(loli.fansub_group.as_deref(), Some("LoliHouse"));
    assert_eq!(loli.episode, Some(8.0));
    assert_eq!(loli.resolution.as_deref(), Some("1080p"));
    assert_eq!(loli.video_codec.as_deref(), Some("HEVC"));
    assert_eq!(
        loli.published_at.as_deref(),
        Some("2025-10-18T14:20:00.000")
    );
    assert!(loli.uri.ends_with(".torrent"));

    let ani = &items[1];
    assert_eq!(ani.fansub_group.as_deref(), Some("ANi"));
    assert_eq!(ani.file_size_bytes, Some(398_458_880));

    let nyaa_tea = &items[2];
    assert_eq!(nyaa_tea.fansub_group.as_deref(), Some("喵萌奶茶屋"));
    assert_eq!(nyaa_tea.episode, Some(8.0));
}

#[test]
fn parses_dmhy_rss_fixture_converting_base32_btih_and_extracting_description_size() {
    let items = parse_dmhy_rss(DMHY_RSS_FIXTURE).expect("parse dmhy");
    assert_eq!(items.len(), 3);

    let loli = &items[0];
    assert_eq!(loli.provider, "dmhy");
    assert!(loli.uri.starts_with("magnet:?xt=urn:btih:"));
    assert!(loli.uri.contains("&dn=Frieren08")); // XML &amp; unescaped
    // Base32 BTIH decoded into lowercase 40-char hex matching Mikan!
    assert_eq!(
        loli.info_hash.as_deref(),
        Some("0123456789abcdef0123456789abcdef01234567")
    );
    // Enclosure length was 0, fell back to "456.2 MB" from description.
    let size = loli.file_size_bytes.expect("parsed size");
    assert!((478_000_000..=479_000_000).contains(&size));

    let vcb = &items[1];
    assert_eq!(vcb.fansub_group.as_deref(), Some("VCB-Studio"));
    assert_eq!(
        vcb.info_hash.as_deref(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
    assert!(vcb.file_size_bytes.unwrap_or(0) > 8_000_000_000);
}

#[test]
fn quality_scorer_ranks_releases_deterministically_within_0_to_100() {
    let pref = SourcePreference::default();

    let bdrip_vcb = make_item(
        "[VCB-Studio] Sousou no Frieren - 08v2 [BDRip 1080p HEVC-10bit FLAC][简繁内封字幕].mkv",
        Some(120),
    );
    let lolihouse_webrip = make_item(
        "[LoliHouse] 葬送的芙莉莲 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        Some(80),
    );
    let ani_webdl_cht = make_item(
        "[ANi] 葬送的芙莉莲 - 08 [1080P][WEB-DL][AAC AVC][CHT].mp4",
        Some(40),
    );
    let unknown_720p_hardsub = make_item(
        "[RandomGroup] Sousou no Frieren - 08 [720p AVC AAC][内嵌字幕].mp4",
        Some(0),
    );

    let ranked = rank_source_items(
        vec![
            unknown_720p_hardsub,
            ani_webdl_cht,
            lolihouse_webrip,
            bdrip_vcb,
        ],
        &pref,
    );

    // All scores strictly clamped into 0..=100.
    for item in &ranked {
        assert!(
            (0..=100).contains(&item.quality_score),
            "score out of range: {}",
            item.quality_score
        );
        assert!(!item.score_reasons.is_empty());
    }

    // VCB BDRip 1080p HEVC-10bit FLAC v2 + 120 seeders & LoliHouse WebRip beat ANi AVC CHT & unknown 720p.
    assert!(ranked[0].quality_score >= ranked[1].quality_score);
    assert!(ranked[1].quality_score > ranked[2].quality_score);
    assert!(ranked[2].quality_score > ranked[3].quality_score);
    assert_eq!(ranked[3].fansub_group.as_deref(), Some("RandomGroup"));

    // Verify revision v3 > v2 > v1 for otherwise identical releases.
    let v1 = score_source_item(
        &make_item("[LoliHouse] Frieren - 08 [1080p HEVC-10bit][CHS]", Some(20)),
        &pref,
    );
    let v2 = score_source_item(
        &make_item(
            "[LoliHouse] Frieren - 08v2 [1080p HEVC-10bit][CHS]",
            Some(20),
        ),
        &pref,
    );
    let v3 = score_source_item(
        &make_item(
            "[LoliHouse] Frieren - 08v3 [1080p HEVC-10bit][CHS]",
            Some(20),
        ),
        &pref,
    );
    assert!(v3.score > v2.score);
    assert!(v2.score > v1.score);

    // Verify blocked group drops to bottom.
    let mut blocked_pref = SourcePreference::default();
    blocked_pref.blocked_groups.push("LoliHouse".to_owned());
    let blocked_score = score_source_item(
        &make_item("[LoliHouse] Frieren - 08 [1080p HEVC-10bit][CHS]", Some(20)),
        &blocked_pref,
    );
    assert!(blocked_score.score < v1.score);
    assert!(blocked_score.score >= 0);

    // Verify helper `evaluate_release_title` and `SourcePreference::from_app_settings`.
    let settings = AppSettings::default();
    let from_settings = SourcePreference::from_app_settings(&settings);
    assert_eq!(
        from_settings.preferred_groups,
        settings.preferred_fansub_groups
    );
    let (parsed, score, reasons) = evaluate_release_title(
        "[LoliHouse] 葬送的芙莉莲 - 01 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        &settings.preferred_fansub_groups,
    );
    assert_eq!(parsed.fansub_group.as_deref(), Some("LoliHouse"));
    assert!(score > 60 && score <= 100);
    assert!(!reasons.is_empty());
}

#[test]
fn aggregator_deduplicates_mikan_and_dmhy_filters_episode_and_tolerates_failures() {
    let mikan_items = parse_mikan_rss(MIKAN_RSS_FIXTURE).expect("mikan");
    let dmhy_items = parse_dmhy_rss(DMHY_RSS_FIXTURE).expect("dmhy");

    let aggregator = SourceAggregator::new()
        .with_provider(Box::new(FixtureProvider {
            id: "mikan",
            items: mikan_items,
        }))
        .with_provider(Box::new(FixtureProvider {
            id: "dmhy",
            items: dmhy_items,
        }))
        .with_provider(Box::new(OnlineSourceProvider::new(
            MockHlsAdapter::default(),
        )))
        .with_provider(Box::new(FailingProvider("flaky-tracker")));

    let query = SourceQuery::new("葬送的芙莉莲").with_episode(8.0);
    let pref = SourcePreference::default();
    let report = aggregator.search_with_report(&query, &pref);

    // Partial failure captured without aborting search.
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].provider_id, "flaky-tracker");

    // Episode 5 item from DMHY must be filtered out; episode 8 + batch [01-12] + mock HLS kept.
    assert!(!report.items.iter().any(|i| i.episode == Some(5.0)));
    assert!(
        report
            .items
            .iter()
            .any(|i| i.fansub_group.as_deref() == Some("VCB-Studio"))
    );
    assert!(
        report
            .items
            .iter()
            .any(|i| i.protocol == SourceProtocol::Hls)
    );

    // LoliHouse ep 8 appeared in BOTH Mikan (.torrent) and DMHY (base32 magnet) with the exact
    // same info hash -> deduplicated into 1 item with magnet URI and exact Mikan byte size!
    let loli_matches: Vec<&MediaSourceItem> = report
        .items
        .iter()
        .filter(|i| i.info_hash.as_deref() == Some("0123456789abcdef0123456789abcdef01234567"))
        .collect();
    assert_eq!(loli_matches.len(), 1);
    assert!(loli_matches[0].uri.starts_with("magnet:?"));
    assert_eq!(loli_matches[0].file_size_bytes, Some(478_360_371));

    // Sorted descending by quality_score.
    for pair in report.items.windows(2) {
        assert!(pair[0].quality_score >= pair[1].quality_score);
    }

    // If ALL providers fail, `search` returns Err.
    let all_fail = SourceAggregator::new().with_provider(Box::new(FailingProvider("down")));
    assert!(all_fail.search(&query, &pref).is_err());
}

#[test]
fn custom_online_source_adapter_maps_to_hls_items() {
    struct CustomAdapter;
    impl OnlineSourceAdapter for CustomAdapter {
        fn adapter_id(&self) -> &'static str {
            "custom-hls"
        }
        fn display_name(&self) -> &'static str {
            "Custom CDN"
        }
        fn search_streams(
            &self,
            query: &SourceQuery,
        ) -> Result<Vec<OnlineStreamCandidate>, SourceError> {
            Ok(vec![OnlineStreamCandidate {
                id: "ep1".to_owned(),
                title: format!("[Custom CDN] {} - 01 [1080p][CHS]", query.keyword),
                stream_url: "https://cdn.example/frieren/1/master.m3u8".to_owned(),
                episode: Some(1.0),
                resolution: Some("1080p".to_owned()),
                subtitle_tags: vec!["CHS".to_owned()],
                referer: None,
                headers: Vec::new(),
            }])
        }
    }

    let provider = OnlineSourceProvider::new(CustomAdapter);
    let items = provider
        .search(&SourceQuery::new("Frieren"))
        .expect("custom search");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].protocol, SourceProtocol::Hls);
    assert_eq!(items[0].uri, "https://cdn.example/frieren/1/master.m3u8");
}

#[test]
fn mikan_and_dmhy_providers_fetch_rss_over_loopback_http() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let handle = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");

            let body = if first.starts_with("GET /RSS/Search?searchstr=") {
                MIKAN_RSS_FIXTURE
            } else if first.starts_with("GET /topics/rss/rss.xml?keyword=") {
                DMHY_RSS_FIXTURE
            } else {
                panic!("unexpected RSS request: {first}");
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).expect("write");
        }
    });

    let base = format!("http://{addr}");
    let mikan = MikanProvider::new(&base);
    let dmhy = DmhyProvider::new(&base);
    let query = SourceQuery::new("葬送的芙莉莲");

    let m_items = mikan.search(&query).expect("mikan http");
    assert_eq!(m_items.len(), 3);

    let d_items = dmhy.search(&query).expect("dmhy http");
    assert_eq!(d_items.len(), 3);

    handle.join().expect("server thread done");
}

#[test]
fn default_aggregator_registers_only_real_providers_without_mock_hls() {
    let agg = SourceAggregator::with_default_providers();
    let ids = agg.provider_ids();
    assert_eq!(
        ids,
        vec![
            "builtin-mikan",
            "builtin-mikan-cn",
            "builtin-dmhy",
            "builtin-animes-garden",
            "builtin-acgrip",
            "builtin-nyaa",
            "builtin-bangumi-moe",
            "builtin-kisssub",
        ]
    );
    assert!(!ids.contains(&"builtin-comicat"));
    assert!(!ids.contains(&"online-hls-mock"));
}

#[test]
fn aggregator_uses_fallback_keywords_and_unnumbered_episode_flag() {
    struct KeywordProvider;

    impl MediaSourceProvider for KeywordProvider {
        fn provider_id(&self) -> &str {
            "kw-test"
        }

        fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
            if query.keyword == "Sousou no Frieren" {
                Ok(vec![MediaSourceItem {
                    id: "kw-1".into(),
                    provider: "kw-test".into(),
                    title: "[LoliHouse] Sousou no Frieren Movie [WebRip 1080p HEVC].mkv".into(),
                    protocol: SourceProtocol::BitTorrent,
                    uri: "magnet:?xt=urn:btih:dddddddddddddddddddddddddddddddddddddddd".into(),
                    info_hash: Some("dddddddddddddddddddddddddddddddddddddddd".into()),
                    fansub_group: Some("LoliHouse".into()),
                    episode: None,
                    resolution: Some("1080p".into()),
                    video_codec: Some("HEVC".into()),
                    subtitle_tags: vec![],
                    file_size_bytes: None,
                    seeders: Some(10),
                    leechers: None,
                    published_at: None,
                    quality_score: 0,
                    score_reasons: vec![],
                    referer: None,
                    user_agent: None,
                    http_headers: Vec::new(),
                    tier: None,
                    tags: Vec::new(),
                }])
            } else {
                Ok(Vec::new())
            }
        }
    }

    let agg = SourceAggregator::new().with_provider(Box::new(KeywordProvider));
    let strict_query = SourceQuery::new("葬送的芙莉莲 剧场版")
        .with_fallback_keyword("Sousou no Frieren")
        .with_episode(1.0);
    let strict_items = agg
        .search(&strict_query, &SourcePreference::default())
        .expect("strict search");
    assert!(
        strict_items.is_empty(),
        "unnumbered movie release must not match when allow_unnumbered_episode is false"
    );

    let movie_query = strict_query.with_allow_unnumbered_episode(true);
    let movie_items = agg
        .search(&movie_query, &SourcePreference::default())
        .expect("fallback movie search");
    assert_eq!(movie_items.len(), 1);
    assert_eq!(movie_items[0].id, "kw-1");
}

#[test]
fn parses_animeko_v2_subscription_and_kazumi_json_preserving_tiers_and_tags() {
    let animeko_json = r#"{
        "schemaVersion": 2,
        "mediaSources": [
            {
                "id": "demo-web",
                "tags": ["hls-ads"],
                "factoryId": "web-selector",
                "version": 2,
                "arguments": {
                    "name": "测试Web源",
                    "tier": 0,
                    "channelTiers": { "直连线": 0, "备用线": 2 },
                    "searchConfig": {
                        "searchUrl": "https://example.com/search?wd={keyword}",
                        "selectorSubjectFormatA": { "selectLists": "a.item" }
                    }
                }
            },
            {
                "id": "demo-rss",
                "factoryId": "rss",
                "version": 2,
                "arguments": {
                    "name": "自定义RSS",
                    "tier": 1,
                    "feedUrl": "https://rss.example.com/search?q={keyword}"
                }
            }
        ]
    }"#;

    let parsed = anineko_source::parse_animeko_sources_json(
        animeko_json,
        Some("https://example.com/sub.json"),
    )
    .expect("parse animeko v2");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].id, "demo-web");
    assert_eq!(parsed[0].tier, 0);
    assert_eq!(parsed[0].tags, vec!["hls-ads"]);
    assert_eq!(
        parsed[0].subscription_url.as_deref(),
        Some("https://example.com/sub.json")
    );
    assert_eq!(parsed[1].kind.factory_id(), "rss");

    let kazumi_json = r#"{
        "name": "Kazumi测试站",
        "baseURL": "https://k.example.com",
        "searchURL": "https://k.example.com/search?wd=@keyword",
        "searchList": "//div[@class='list']//li",
        "searchName": "//h3/a/text()",
        "searchResult": "//h3/a",
        "chapterRoads": "//div[@class='playlist']",
        "chapterResult": "//a"
    }"#;
    let kz = anineko_source::parse_animeko_sources_json(kazumi_json, None).expect("parse kazumi");
    assert_eq!(kz.len(), 1);
    assert_eq!(kz[0].name, "Kazumi测试站");
    assert_eq!(kz[0].kind.factory_id(), "kazumi");
}

#[test]
fn web_selector_and_kazumi_and_json_api_work_over_loopback_http() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let handle = std::thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");

            let (ctype, body) = if path.starts_with("/search") {
                (
                    "text/html; charset=utf-8",
                    r#"<html><body><div class="res"><a class="item" href="/anime/42">葬送的芙莉莲</a></div></body></html>"#,
                )
            } else if path.starts_with("/anime/42") {
                (
                    "text/html; charset=utf-8",
                    r#"<html><body>
                        <div class="tabs"><span class="tab">直连线</span></div>
                        <div class="playlist"><a href="/play/42-1">第01集</a><a href="/play/42-2">第02集</a></div>
                    </body></html>"#,
                )
            } else if path.starts_with("/play/42-1") {
                (
                    "text/html; charset=utf-8",
                    r#"<html><body><script>var player_aaaa={"url":"https://cdn.example.net/v/ep01/index.m3u8"};</script></body></html>"#,
                )
            } else if path.starts_with("/api/search") {
                (
                    "application/json",
                    r#"{"data":{"list":[{"id":"s1","name":"葬送的芙莉莲"}]}}"#,
                )
            } else if path.starts_with("/api/eps") {
                (
                    "application/json",
                    r#"[{"name":"第01集","url":"https://api-cdn.example.net/ep01.mp4"}]"#,
                )
            } else {
                ("text/plain", "not found")
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let cfg_web = anineko_core::StreamingSourceConfig {
        id: "ws-1".into(),
        name: "MockWeb".into(),
        enabled: true,
        tier: 2,
        tags: vec!["hls-ads".into()],
        subscription_url: None,
        kind: anineko_core::StreamingSourceKind::AnimekoWebSelector {
            arguments: serde_json::json!({
                "name": "MockWeb",
                "tier": 2,
                "channelTiers": { "直连线": 0 },
                "searchConfig": {
                    "searchUrl": format!("{base}/search?wd={{keyword}}"),
                    "subjectFormatId": "a",
                    "selectorSubjectFormatA": { "selectLists": "a.item" },
                    "channelFormatId": "index-grouped",
                    "selectorChannelFormatFlattened": {
                        "selectChannelNames": ".tabs .tab",
                        "selectEpisodeLists": ".playlist",
                        "selectEpisodesFromList": "a",
                        "matchEpisodeSortFromName": "第(?<sort>\\d+)集"
                    }
                }
            }),
        },
    };

    let cfg_json = anineko_core::StreamingSourceConfig {
        id: "ja-1".into(),
        name: "MockJsonApi".into(),
        enabled: true,
        tier: 1,
        tags: Vec::new(),
        subscription_url: None,
        kind: anineko_core::StreamingSourceKind::AnimekoJsonApi {
            arguments: serde_json::json!({
                "searchConfig": {
                    "searchUrl": format!("{base}/api/search?q={{keyword}}"),
                    "selectNames": "$.data.list[*].name",
                    "selectIds": "$.data.list[*].id",
                    "episodesUrl": format!("{base}/api/eps?id={{id}}"),
                    "selectEpisodeNames": "$[*].name",
                    "selectVideoUrl": "$[*].url",
                    "headers": { "X-Secret-Api-Key": "must-not-leak" },
                    "videoHeaders": { "Origin": "https://player.example" },
                    "referer": "https://player.example/"
                }
            }),
        },
    };

    let agg = SourceAggregator::from_configs(&[cfg_web, cfg_json]);
    let items = agg
        .search(
            &SourceQuery::new("葬送的芙莉莲").with_episode(1.0),
            &SourcePreference::default(),
        )
        .expect("aggregated search");
    assert_eq!(items.len(), 2);

    let ws = items
        .iter()
        .find(|i| i.provider == "MockWeb")
        .expect("web item");
    assert_eq!(ws.protocol, SourceProtocol::Hls);
    assert_eq!(ws.uri, "https://cdn.example.net/v/ep01/index.m3u8");
    assert_eq!(ws.tier, Some(0)); // channelTiers["直连线"] overrides source tier 2 -> 0
    assert!(
        ws.referer
            .as_deref()
            .is_some_and(|r| r.contains("/play/42-1"))
    );

    let ja = items
        .iter()
        .find(|i| i.provider == "MockJsonApi")
        .expect("json api item");
    assert_eq!(ja.protocol, SourceProtocol::Http);
    assert_eq!(ja.uri, "https://api-cdn.example.net/ep01.mp4");
    assert!(!ja.http_headers.iter().any(|(k, _)| k == "X-Secret-Api-Key"));
    assert_eq!(
        ja.http_headers,
        vec![("Origin".into(), "https://player.example".into())]
    );

    drop(handle);
}

#[test]
fn kazumi_custom_api_jellyfin_webdav_and_alist_work_over_loopback_http() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");
    let base_clone = base.clone();

    let handle = std::thread::spawn(move || {
        for _ in 0..20 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
            let mut raw = Vec::with_capacity(4096);
            let mut chunk = [0u8; 2048];
            let mut expected_total: Option<usize> = None;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&chunk[..n]);
                        if expected_total.is_none()
                            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            let hdr = String::from_utf8_lossy(&raw[..pos]);
                            let clen = hdr
                                .lines()
                                .find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.trim()
                                        .eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            expected_total = Some(pos + 4 + clen);
                        }
                        if let Some(target) = expected_total
                            && raw.len() >= target
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let req = String::from_utf8_lossy(&raw);
            let first_line = req.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("GET");
            let path = parts.next().unwrap_or("/");

            let (status, ctype, body) = if path.starts_with("/kz/search") {
                (
                    "200 OK",
                    "text/html; charset=utf-8",
                    r#"<html><body><ul class="kz-list"><li><h2><a href="/kz/detail/1">葬送的芙莉莲</a></h2></li></ul></body></html>"#.to_owned(),
                )
            } else if path.starts_with("/kz/detail/1") {
                (
                    "200 OK",
                    "text/html; charset=utf-8",
                    r#"<html><body><div id="playlist"><a href="/kz/play/1-2">第02话</a></div></body></html>"#.to_owned(),
                )
            } else if path.starts_with("/kz/play/1-2") {
                (
                    "200 OK",
                    "text/html; charset=utf-8",
                    r#"<html><body><video src="https://kz-cdn.example/ep02.m3u8"></video></body></html>"#.to_owned(),
                )
            } else if path.starts_with("/custom/api") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"items":[{"title":"[Custom] Frieren - 02 [1080p]","url":"https://custom.example/ep02.m3u8","episode":2,"referer":"https://custom.example/"}]}"#.to_owned(),
                )
            } else if path.starts_with("/jf/Items") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"Items":[{"Id":"ser-1","Name":"葬送的芙莉莲"}]}"#.to_owned(),
                )
            } else if path.starts_with("/jf/Shows/ser-1/Episodes") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"Items":[{"Id":"ep-2","Name":"魔法之梦","IndexNumber":2,"MediaSources":[{"Size":123456,"MediaStreams":[{"Type":"Video","Height":1080,"Codec":"hevc"}]}]}]}"#.to_owned(),
                )
            } else if method == "PROPFIND" && path.starts_with("/dav/") {
                (
                    "207 Multi-Status",
                    "application/xml; charset=utf-8",
                    r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/Frieren%20-%2002%20%5B1080p%5D.mkv</d:href><d:propstat><d:prop><d:displayname>Frieren - 02 [1080p].mkv</d:displayname><d:getcontentlength>99999</d:getcontentlength><d:resourcetype/></d:prop></d:propstat></d:response></d:multistatus>"#.to_owned(),
                )
            } else if path == "/alist/api/fs/search" {
                (
                    "200 OK",
                    "application/json",
                    r#"{"code":200,"data":{"content":[{"parent":"/Anime","name":"Frieren - 02 [1080p].mp4","is_dir":false,"size":88888}]}}"#.to_owned(),
                )
            } else if path == "/alist/api/fs/get" {
                (
                    "200 OK",
                    "application/json",
                    format!(
                        r#"{{"code":200,"data":{{"raw_url":"{base_clone}/alist/raw/ep02.mp4"}}}}"#
                    ),
                )
            } else {
                ("404 Not Found", "text/plain", "not found".to_owned())
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
        }
    });

    let configs = vec![
        anineko_core::StreamingSourceConfig {
            id: "kz-1".into(),
            name: "KazumiMock".into(),
            enabled: true,
            tier: 1,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::KazumiRule {
                rule: serde_json::json!({
                    "name": "KazumiMock",
                    "baseURL": base,
                    "searchURL": format!("{base}/kz/search?wd=@keyword"),
                    "searchList": "//ul[@class='kz-list']//li",
                    "searchName": "//h2/a/text()",
                    "searchResult": "//h2/a",
                    "chapterRoads": "//div[@id='playlist']",
                    "chapterResult": "//a"
                }),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "api-1".into(),
            name: "CustomApiMock".into(),
            enabled: true,
            tier: 1,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::CustomHttpApi {
                endpoint_url: format!("{base}/custom/api?q={{keyword}}&ep={{episode}}"),
                api_key: Some("tok-123".into()),
                headers: Vec::new(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "jf-1".into(),
            name: "JellyfinMock".into(),
            enabled: true,
            tier: 0,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::Jellyfin {
                server_url: format!("{base}/jf"),
                api_key: "jf-key".into(),
                user_id: None,
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "dav-1".into(),
            name: "WebDavMock".into(),
            enabled: true,
            tier: 0,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::WebDav {
                base_url: format!("{base}/dav"),
                username: Some("user".into()),
                password: Some("pass".into()),
                root_path: "/".into(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "al-1".into(),
            name: "AlistMock".into(),
            enabled: true,
            tier: 0,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::Alist {
                server_url: format!("{base}/alist"),
                token: Some("alist-tok".into()),
                root_path: "/Anime".into(),
            },
        },
    ];

    let agg = SourceAggregator::from_configs(&configs);
    let report = agg.search_with_report(
        &SourceQuery::new("Frieren").with_episode(2.0),
        &SourcePreference::default(),
    );
    assert!(
        report.failures.is_empty(),
        "failures: {:?}",
        report.failures
    );
    assert_eq!(report.items.len(), 5);

    let dav_item = report
        .items
        .iter()
        .find(|i| i.provider == "WebDavMock")
        .expect("dav item");
    assert!(
        dav_item
            .http_headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v.starts_with("Basic "))
    );

    let jf_item = report
        .items
        .iter()
        .find(|i| i.provider == "JellyfinMock")
        .expect("jellyfin item");
    assert!(
        jf_item
            .uri
            .contains("/jf/Videos/ep-2/stream?static=true&api_key=jf-key")
    );

    let kz_item = report
        .items
        .iter()
        .find(|i| i.provider == "KazumiMock")
        .expect("kazumi item");
    assert_eq!(kz_item.uri, "https://kz-cdn.example/ep02.m3u8");

    drop(handle);
}

#[test]
fn all_bt_magnet_sites_and_animeko_factory_ids_work_over_loopback_http() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let handle = thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            let path = first_line.split_whitespace().nth(1).unwrap_or("/");

            let (status, ctype, body) = if path.starts_with("/.xml") {
                (
                    "200 OK",
                    "application/xml; charset=utf-8",
                    r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>ACG.RIP</title>
<item>
  <title>[LoliHouse] Frieren - 08 [1080p]</title>
  <link>https://acg.rip/t/123456</link>
  <description>Size: 420.5 MiB</description>
  <enclosure url="https://acg.rip/t/123456.torrent" length="440926208" type="application/x-bittorrent" />
</item>
</channel></rss>"#
                        .to_owned(),
                )
            } else if path.starts_with("/?page=rss") {
                (
                    "200 OK",
                    "application/xml; charset=utf-8",
                    r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:nyaa="https://nyaa.si/xmlns/nyaa"><channel><title>Nyaa</title>
<item>
  <title>[SubsPlease] Frieren - 08 (1080p) [ABC12345].mkv</title>
  <link>https://nyaa.si/view/1900001</link>
  <nyaa:seeders>188</nyaa:seeders>
  <nyaa:leechers>14</nyaa:leechers>
  <nyaa:size>1.3 GiB</nyaa:size>
  <nyaa:infoHash>1111111111111111111111111111111111111111</nyaa:infoHash>
</item>
</channel></rss>"#
                        .to_owned(),
                )
            } else if path.starts_with("/api/v2/torrent/search") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"torrents":[{
                        "_id":"bm-1",
                        "title":"[ANi] Frieren - 08 [1080P][WEB-DL]",
                        "infoHash":"2222222222222222222222222222222222222222",
                        "magnet":"magnet:?xt=urn:btih:2222222222222222222222222222222222222222",
                        "size":"512 MB",
                        "seeders":64,
                        "leechers":5
                    }]}"#
                        .to_owned(),
                )
            } else if path.starts_with("/resources") {
                (
                    "200 OK",
                    "application/json",
                    r#"{"ok":true,"resources":[{
                        "id":991,
                        "title":"[Nekomoe] Frieren - 08 [1080p]",
                        "magnet":"magnet:?xt=urn:btih:3333333333333333333333333333333333333333&tr=https://t.example/announce",
                        "size":"610 MB",
                        "pubDate":"2025-10-18T14:20:00Z",
                        "provider":"dmhy"
                    }]}"#
                        .to_owned(),
                )
            } else if path.starts_with("/rss-") {
                (
                    "200 OK",
                    "application/xml; charset=utf-8",
                    r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0"><channel><title>Kisssub</title>
<item>
  <title>[KisssubTest] Frieren - 08 [1080p]</title>
  <link>https://www.kisssub.org/show-4444444444444444444444444444444444444444.html</link>
  <description>大小：480 MB</description>
</item>
</channel></rss>"#
                        .to_owned(),
                )
            } else {
                ("404 Not Found", "text/plain", "not found".into())
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    // 1. Animeko factoryId recognition for all BT sources
    let animeko_bt_json = r#"{
        "schemaVersion": 2,
        "mediaSources": [
            { "id": "bt-mikancn", "factoryId": "mikan-cn", "arguments": { "name": "Mikan CN" } },
            { "id": "bt-ag", "factoryId": "animes.garden", "arguments": { "name": "AnimesGarden" } },
            { "id": "bt-acg", "factoryId": "acg.rip", "arguments": { "name": "AcgRip" } },
            { "id": "bt-nyaa", "factoryId": "nyaa", "arguments": { "name": "Nyaa" } },
            { "id": "bt-bm", "factoryId": "bangumi.moe", "arguments": { "name": "BangumiMoe" } },
            { "id": "bt-kiss", "factoryId": "kisssub", "arguments": { "name": "Kisssub" } },
            { "id": "bt-comicat", "factoryId": "comicat", "arguments": { "name": "Comicat" } }
        ]
    }"#;
    let parsed_bt = anineko_source::parse_animeko_sources_json(animeko_bt_json, None)
        .expect("parse animeko bt factoryIds");
    assert_eq!(parsed_bt.len(), 7);
    assert!(matches!(
        &parsed_bt[0].kind,
        anineko_core::StreamingSourceKind::Mikan { base_url } if base_url == "https://mikanime.tv"
    ));
    assert!(matches!(
        &parsed_bt[1].kind,
        anineko_core::StreamingSourceKind::AnimesGarden { .. }
    ));
    assert!(matches!(
        &parsed_bt[2].kind,
        anineko_core::StreamingSourceKind::AcgRip { .. }
    ));
    assert!(matches!(
        &parsed_bt[3].kind,
        anineko_core::StreamingSourceKind::Nyaa { .. }
    ));
    assert!(matches!(
        &parsed_bt[4].kind,
        anineko_core::StreamingSourceKind::BangumiMoe { .. }
    ));
    assert!(matches!(
        &parsed_bt[6].kind,
        anineko_core::StreamingSourceKind::Kisssub { base_url } if base_url == "https://www.comicat.org"
    ));

    // 2. Distinct provider_ids on custom Mikan instances
    let m1 = MikanProvider::with_meta("mikan-primary", "Mikan 主站", &base, 2, Vec::new());
    let m2 = MikanProvider::with_meta("mikan-cn", "Mikan CN", &base, 2, Vec::new());
    assert_eq!(m1.provider_id(), "mikan-primary");
    assert_eq!(m2.provider_id(), "mikan-cn");

    // 3. Aggregate all 5 new BT sites against loopback server
    let configs = vec![
        anineko_core::StreamingSourceConfig {
            id: "acgrip-test".into(),
            name: "ACG.RIP".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::AcgRip {
                base_url: base.clone(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "nyaa-test".into(),
            name: "Nyaa".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::Nyaa {
                base_url: base.clone(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "bm-test".into(),
            name: "萌番组".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::BangumiMoe {
                base_url: base.clone(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "ag-test".into(),
            name: "Animes.Garden".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::AnimesGarden {
                base_url: base.clone(),
            },
        },
        anineko_core::StreamingSourceConfig {
            id: "kiss-test".into(),
            name: "爱恋".into(),
            enabled: true,
            tier: 2,
            tags: Vec::new(),
            subscription_url: None,
            kind: anineko_core::StreamingSourceKind::Kisssub { base_url: base },
        },
    ];

    let agg = SourceAggregator::from_configs(&configs);
    let report = agg.search_with_report(
        &SourceQuery::new("Frieren").with_episode(8.0),
        &SourcePreference::default(),
    );
    assert!(
        report.failures.is_empty(),
        "failures: {:?}",
        report.failures
    );
    assert_eq!(report.items.len(), 5);

    let nyaa_item = report
        .items
        .iter()
        .find(|i| i.provider == "Nyaa")
        .expect("nyaa item");
    assert_eq!(nyaa_item.seeders, Some(188));
    assert_eq!(nyaa_item.leechers, Some(14));
    assert_eq!(
        nyaa_item.info_hash.as_deref(),
        Some("1111111111111111111111111111111111111111")
    );
    assert!(
        nyaa_item
            .uri
            .starts_with("magnet:?xt=urn:btih:1111111111111111111111111111111111111111")
    );

    let kiss_item = report
        .items
        .iter()
        .find(|i| i.provider == "爱恋")
        .expect("kisssub item");
    assert_eq!(
        kiss_item.info_hash.as_deref(),
        Some("4444444444444444444444444444444444444444")
    );
    assert!(
        kiss_item
            .uri
            .starts_with("magnet:?xt=urn:btih:4444444444444444444444444444444444444444")
    );

    let bm_item = report
        .items
        .iter()
        .find(|i| i.provider == "萌番组")
        .expect("bangumi.moe item");
    assert_eq!(bm_item.seeders, Some(64));

    let ag_item = report
        .items
        .iter()
        .find(|i| i.provider == "Animes.Garden")
        .expect("animes.garden item");
    assert!(ag_item.tags.iter().any(|t| t == "mirror:dmhy"));

    drop(handle);
}

#[test]
fn parses_animeko_media_source_saves_instances_and_nested_rss_config() {
    let raw = r#"{
        "instances": [
            {
                "instanceId": "builtin-mikan-id",
                "mediaSourceId": "mikan",
                "isEnabled": true,
                "config": {}
            },
            {
                "instanceId": "inst-rss-1",
                "mediaSourceId": "rss-src-1",
                "factoryId": "rss",
                "isEnabled": false,
                "config": {
                    "serializedArguments": {
                        "name": "MockGardenRss",
                        "searchConfig": {
                            "searchUrl": "https://mock.local/feed.xml?filter=[{\"type\":\"动画\",\"search\":[\"{keyword}\"]}]"
                        }
                    },
                    "subscriptionId": "sub-bt"
                }
            },
            {
                "instanceId": "inst-ws-1",
                "mediaSourceId": "ws-src-1",
                "factoryId": "web-selector",
                "isEnabled": true,
                "config": {
                    "serializedArguments": {
                        "name": "MockWebSelector",
                        "tier": 1,
                        "searchConfig": {
                            "searchUrl": "https://example.invalid/search?wd={keyword}"
                        }
                    },
                    "subscriptionId": "sub-css"
                }
            }
        ]
    }"#;

    let parsed =
        anineko_source::parse_animeko_sources_json(raw, Some("https://mock.local/sub.json"))
            .expect("parse mediaSourceSaves instances");
    assert_eq!(parsed.len(), 2);

    assert_eq!(parsed[0].id, "rss-src-1");
    assert_eq!(parsed[0].name, "MockGardenRss");
    assert!(!parsed[0].enabled);
    assert_eq!(
        parsed[0].subscription_url.as_deref(),
        Some("https://mock.local/sub.json")
    );
    assert!(matches!(
        &parsed[0].kind,
        anineko_core::StreamingSourceKind::GenericRss { feed_url }
            if feed_url.contains("filter=[{\"type\":\"动画\"")
    ));

    assert_eq!(parsed[1].id, "ws-src-1");
    assert_eq!(parsed[1].name, "MockWebSelector");
    assert!(parsed[1].enabled);
    assert_eq!(parsed[1].tier, 1);
    assert!(matches!(
        &parsed[1].kind,
        anineko_core::StreamingSourceKind::AnimekoWebSelector { .. }
    ));
}

#[test]
fn web_selector_supports_ep_and_ch_named_groups_cookies_and_video_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let (tx_req, rx_req) = std::sync::mpsc::channel::<String>();
    let handle = thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let first_line = req.lines().next().unwrap_or("");
            let path = first_line.split_whitespace().nth(1).unwrap_or("/");
            let _ = tx_req.send(req.clone());

            let body = if path.starts_with("/search") {
                r#"<html><body>
                    <div class="card"><a href="/detail/1" title="Frieren">Frieren</a></div>
                </body></html>"#
                    .to_owned()
            } else if path.starts_with("/detail/1") {
                r#"<html><body>
                    <div class="tabs"><span class="tab">LineA1</span></div>
                    <div class="ep-list">
                        <a href="/play/1-4">第 4 话</a>
                        <a href="/play/1-5">5</a>
                    </div>
                </body></html>"#
                    .to_owned()
            } else if path.starts_with("/play/1-5") {
                r#"<html><body>
                    <script>var player_aaaa={"url":"https:\/\/mock.local\/ep05.m3u8"};</script>
                </body></html>"#
                    .to_owned()
            } else {
                "not found".to_owned()
            };

            let status = if body == "not found" {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let args = serde_json::json!({
        "name": "NamedGroupMock",
        "tier": 1,
        "searchConfig": {
            "searchUrl": format!("{base}/search?wd={{keyword}}"),
            "subjectFormatId": "a",
            "selectorSubjectFormatA": {
                "selectLists": ".card a",
                "preferShorterName": true
            },
            "channelFormatId": "index-grouped",
            "selectorChannelFormatFlattened": {
                "selectChannelNames": ".tabs .tab",
                "matchChannelName": "^(?<ch>.+?)(\\d+)?$",
                "selectEpisodeLists": ".ep-list",
                "selectEpisodesFromList": "a",
                "matchEpisodeSortFromName": "(第\\s*(?<ep>.+)\\s*[话集])|(\\d+)"
            },
            "defaultResolution": "1080P",
            "defaultSubtitleLanguage": "CHS",
            "matchVideo": {
                "cookies": "quality=1080",
                "addHeadersToVideo": {
                    "referer": "https://cdn.example.invalid/",
                    "userAgent": "MockAgent/2.0"
                }
            }
        }
    });

    let provider = anineko_source::AnimekoWebSelectorProvider::new(
        "ws-named",
        "NamedGroupMock",
        1,
        vec![],
        args,
    );
    let items = provider
        .search(&SourceQuery::new("Frieren").with_episode(5.0))
        .expect("search named group web selector");
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.episode, Some(5.0));
    assert_eq!(item.fansub_group.as_deref(), Some("LineA"));
    assert_eq!(item.uri, "https://mock.local/ep05.m3u8");
    assert_eq!(
        item.referer.as_deref(),
        Some("https://cdn.example.invalid/")
    );
    assert_eq!(item.user_agent.as_deref(), Some("MockAgent/2.0"));

    let mut reqs = Vec::new();
    while let Ok(r) = rx_req.try_recv() {
        reqs.push(r);
    }
    assert_eq!(reqs.len(), 3);
    for r in &reqs {
        let lower = r.to_ascii_lowercase();
        assert!(
            lower.contains("cookie: quality=1080"),
            "missing cookie in {r}"
        );
        assert!(
            lower.contains("user-agent: mockagent/2.0"),
            "missing UA in {r}"
        );
    }

    drop(handle);
}

#[test]
fn normalize_request_url_encodes_json_brackets_and_non_ascii_query() {
    let raw = r#"https://example.invalid/feed.xml?filter=[{"type":"动画","search":["芙莉莲"]}]"#;
    let normalized = anineko_source::http::normalize_request_url(raw);
    assert!(!normalized.contains('['));
    assert!(!normalized.contains(']'));
    assert!(!normalized.contains('{'));
    assert!(!normalized.contains('}'));
    assert!(!normalized.contains('"'));
    assert!(normalized.contains("%5B"));
    assert!(normalized.contains("%5D"));
    assert!(normalized.contains("%7B"));
    assert!(normalized.contains("%7D"));
    assert!(normalized.contains("%22"));
    assert!(
        normalized.parse::<ureq::http::Uri>().is_ok(),
        "normalized URL must be a valid http::Uri: {normalized}"
    );
}

#[test]
fn animeko_json_api_v1_nested_schema_and_header_isolation() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");
    let (tx_req, rx_req) = std::sync::mpsc::channel::<String>();

    let handle = std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
            let mut raw = Vec::with_capacity(4096);
            let mut chunk = [0u8; 2048];
            let mut expected_total: Option<usize> = None;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&chunk[..n]);
                        if expected_total.is_none()
                            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                        {
                            let hdr = String::from_utf8_lossy(&raw[..pos]);
                            let cl = hdr
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    k.trim()
                                        .eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            expected_total = Some(pos + 4 + cl);
                        }
                        if expected_total.is_some_and(|total| raw.len() >= total) {
                            break;
                        }
                    }
                }
            }
            let req = String::from_utf8_lossy(&raw).into_owned();
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let _ = tx_req.send(req.clone());

            let body = if path == "/rpc/search" {
                r#"[{"id":502,"title":"葬送的芙莉莲"}]"#
            } else if path == "/rpc/detail" {
                r#"{
                    "sources": [{
                        "name": "主线-1",
                        "episodes": [
                            {"id": 7685, "kind": "sp", "title": "特别篇", "episode_number": 1},
                            {"id": 7686, "kind": "main", "title": "冒险的终点", "episode_number": 1}
                        ]
                    }]
                }"#
            } else if path == "/fn/play" {
                r#"{
                    "url": "https://cdn.example.invalid/fallback.mp4",
                    "candidates": [
                        {
                            "source_name": "主线-1",
                            "url": "https://cdn.example.invalid/ep01.mp4",
                            "expected_bytes": 337731874
                        }
                    ]
                }"#
            } else {
                "{}"
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let args = serde_json::json!({
        "name": "NestedJsonMock",
        "tier": 0,
        "searchConfig": {
            "headers": "apikey: secret-key\nAuthorization: Bearer secret-token",
            "defaultResolution": "1080P",
            "defaultSubtitleLanguage": "CHS",
            "search": {
                "request": {
                    "url": format!("{base}/rpc/search"),
                    "method": "POST",
                    "body": "{\"search_term\":\"{keyword}\",\"page_number\":{page},\"items_per_page\":{pageSize}}"
                },
                "pageSize": 20,
                "selectItems": "$[*]",
                "selectName": "$.title",
                "selectId": "$.id"
            },
            "subject": {
                "request": {
                    "url": format!("{base}/rpc/detail"),
                    "method": "POST",
                    "body": "{\"p_id\":{id}}"
                },
                "channelFormatId": "grouped",
                "channelFormatGrouped": {
                    "selectChannels": "$.sources[*]",
                    "selectChannelName": "$.name"
                },
                "episodes": {
                    "selectEpisodes": "$.episodes[*]",
                    "selectName": "$.title",
                    "selectId": "$.id",
                    "selectSort": "$.episode_number",
                    "selectType": "$.kind",
                    "typeMapping": "main=MainStory\nsp=SP"
                }
            },
            "play": {
                "request": {
                    "url": format!("{base}/fn/play"),
                    "method": "POST",
                    "body": "{\"episode_id\":{id}}"
                },
                "selectCandidates": "$.candidates[*]",
                "selectCandidateChannel": "$.source_name",
                "selectVideoUrl": "$.url",
                "referer": "https://player.example.invalid/"
            }
        }
    });

    let provider =
        anineko_source::AnimekoJsonApiProvider::new("ja-v1", "NestedJsonMock", 0, vec![], args);
    let items = provider
        .search(&SourceQuery::new("芙莉莲").with_episode(1.0))
        .expect("search nested json api");
    assert_eq!(items.len(), 2);
    // MainStory episode is prioritized first
    assert!(items[0].title.contains("冒险的终点"));
    assert_eq!(items[0].uri, "https://cdn.example.invalid/ep01.mp4");
    assert_eq!(items[0].file_size_bytes, Some(337_731_874));
    assert_eq!(items[0].resolution.as_deref(), Some("1080P"));
    assert_eq!(items[0].subtitle_tags, vec!["CHS".to_owned()]);
    assert!(!items[0].http_headers.iter().any(|(k, _)| k == "apikey"));

    let search_req = rx_req.recv().expect("search req");
    let lower = search_req.to_ascii_lowercase();
    assert!(lower.contains("apikey: secret-key"));
    assert!(search_req.contains("\"search_term\":\"芙莉莲\""));

    let _ = handle.join();
}

#[test]
fn web_selector_json_path_indexed_supports_link_template() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let handle = std::thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");

            let (ctype, body) = if path.starts_with("/ajax/suggest") {
                (
                    "application/json",
                    r#"{"list":[{"id":88,"name":"葬送的芙莉莲"}]}"#,
                )
            } else if path == "/voddetail/88.html" {
                (
                    "text/html; charset=utf-8",
                    r#"<html><body>
                        <div class="tabs"><span class="tab">直连</span></div>
                        <div class="eps"><a href="/play/88-1.html">第01集</a></div>
                    </body></html>"#,
                )
            } else {
                (
                    "text/html; charset=utf-8",
                    r#"<html><body><video src="https://cdn.example.invalid/88-1.m3u8"></video></body></html>"#,
                )
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let args = serde_json::json!({
        "name": "TemplateMock",
        "tier": 1,
        "searchConfig": {
            "searchUrl": format!("{base}/ajax/suggest?wd={{keyword}}"),
            "subjectFormatId": "json-path-indexed",
            "selectorSubjectFormatJsonPathIndexed": {
                "selectLinks": "$.list[*]['id']",
                "selectNames": "$.list[*]['name']",
                "linkTemplate": "/voddetail/{value}.html"
            },
            "channelFormatId": "index-grouped",
            "selectorChannelFormatFlattened": {
                "selectChannelNames": ".tabs .tab",
                "selectEpisodeLists": ".eps",
                "selectEpisodesFromList": "a"
            }
        }
    });

    let provider =
        anineko_source::AnimekoWebSelectorProvider::new("ws-tmpl", "TemplateMock", 1, vec![], args);
    let items = provider
        .search(&SourceQuery::new("芙莉莲").with_episode(1.0))
        .expect("search linkTemplate");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].uri, "https://cdn.example.invalid/88-1.m3u8");
    assert_eq!(items[0].protocol, SourceProtocol::Hls);

    let _ = handle.join();
}

#[test]
fn subscription_default_enable_policy_filters_low_tier_ads_and_adult() {
    let raw = serde_json::json!({
        "schemaVersion": 2,
        "mediaSources": [
            { "id": "t0-clean", "factoryId": "web-selector", "arguments": { "name": "T0源", "tier": 0, "searchConfig": {} } },
            { "id": "t2-clean", "factoryId": "web-selector", "arguments": { "name": "T2源", "tier": 2, "searchConfig": {} } },
            { "id": "t2-ads", "factoryId": "web-selector", "tags": ["hls-ads"], "arguments": { "name": "T2广告", "tier": 2, "searchConfig": {} } },
            { "id": "t3-clean", "factoryId": "web-selector", "arguments": { "name": "T3源", "tier": 3, "searchConfig": {} } },
            { "id": "hanime1-1080p", "factoryId": "web-selector", "arguments": { "name": "hanime1", "tier": 1, "searchConfig": {} } }
        ]
    })
    .to_string();

    let sub_parsed =
        anineko_source::parse_animeko_sources_json(&raw, Some("https://sub.example/css1.json"))
            .expect("parse subscription");
    let enabled_map: std::collections::HashMap<_, _> = sub_parsed
        .iter()
        .map(|s| (s.id.as_str(), s.enabled))
        .collect();
    assert_eq!(enabled_map.get("t0-clean"), Some(&true));
    assert_eq!(enabled_map.get("t2-clean"), Some(&true));
    assert_eq!(enabled_map.get("t2-ads"), Some(&false));
    assert_eq!(enabled_map.get("t3-clean"), Some(&false));
    assert_eq!(enabled_map.get("hanime1-1080p"), Some(&false));

    // Manual JSON import (without subscription URL) enables all imported rules by default
    let manual_parsed =
        anineko_source::parse_animeko_sources_json(&raw, None).expect("parse manual");
    assert!(manual_parsed.iter().all(|s| s.enabled));
}

#[test]
fn fetch_subscription_resolves_kazumi_index_json() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");

    let handle = std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");

            let body = if path == "/index.json" {
                r#"[
                    {"name": "AGE", "version": "1.6", "useNativePlayer": true},
                    {"name": "OldSite", "version": "1.0", "useNativePlayer": true, "deprecated": true}
                ]"#
            } else if path == "/AGE.json" {
                r#"{
                    "api": "5",
                    "type": "anime",
                    "name": "AGE",
                    "version": "1.6",
                    "baseURL": "https://www.agedm.io/",
                    "searchURL": "https://www.agedm.io/search?query=@keyword",
                    "searchList": "//div",
                    "searchName": "//a",
                    "searchResult": "//a"
                }"#
            } else {
                "[]"
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let index_url = format!("{base}/index.json");
    let parsed =
        anineko_source::fetch_animeko_subscription(&index_url).expect("fetch kazumi index");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "AGE");
    assert_eq!(parsed[0].tier, 2);
    assert_eq!(
        parsed[0].subscription_url.as_deref(),
        Some(index_url.as_str())
    );
    assert!(matches!(
        parsed[0].kind,
        anineko_core::StreamingSourceKind::KazumiRule { .. }
    ));

    let _ = handle.join();
}
