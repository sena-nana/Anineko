//! Enriched offline Bangumi + download + library catalog builder
//! layered directly on top of `anineko_core::demo_catalog()`.

use anineko_core::{
    AirDay, BangumiSubject, CollectionStatus, DemoCatalog, DownloadBackendKind, DownloadFileEntry,
    DownloadId, DownloadState, DownloadTaskSnapshot, EpisodeInfo, EpisodeStatus, FilePriority,
    LibraryEntry, MediaSourceItem, PeerInfo, PieceState, ScheduleDay, ScheduleEntry,
    SourceProtocol, SpeedSample, StorageIntent, SubjectImages, TrackerInfo, demo_catalog,
};

/// Single daily activity point for the Bangumi check-in heatmap in My Tracking.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityDay {
    pub date: String,
    pub episodes_watched: f32,
}

/// Builds a rich, deterministic catalog starting from `anineko_core::demo_catalog()`
/// and augmenting it with a full 7-day schedule, 8 high-rated seasonal subjects,
/// multi-state download tasks, and 24-point speed curves.
#[must_use]
pub fn rich_demo_catalog() -> DemoCatalog {
    let mut catalog = demo_catalog();

    // Ensure subject #4 (Dandadan) has episodes so clicking into its Detail Hub works smoothly.
    if let Some(dandadan) = catalog.subjects.iter_mut().find(|s| s.id == 467_461)
        && dandadan.episodes.is_empty()
    {
        dandadan.episodes = build_episodes(467_461, 12, 0, 12, None, "胆大党");
    }

    // Add 4 more curated seasonal / high-score anime so the 2:3 poster wall and Mon-Sun
    // broadcast calendar feel authentic and lively.
    let extra_subjects = vec![
        BangumiSubject {
            id: 425_998,
            name: "薬屋のひとりごと".into(),
            name_cn: "药屋少女的呢喃".into(),
            summary: "出身花街的药师少女猫猫在后宫之中凭借毒理与推理拆解重重宫廷谜团。".into(),
            score: 8.5,
            rank: Some(34),
            air_date: "2023-10-21".into(),
            air_day: Some(AirDay::Saturday),
            air_time: Some("24:55".into()),
            total_episodes: 24,
            aired_episodes: 20,
            watched_episodes: 16,
            season_number: 1,
            studio: Some("OLM × TOHO animation".into()),
            tags: vec!["推理".into(), "古风".into(), "剧情".into()],
            images: SubjectImages {
                poster_url: "poster://425998".into(),
                backdrop_url: Some("backdrop://425998".into()),
                thumbnail_url: Some("thumb://425998".into()),
            },
            collection: Some(CollectionStatus::Watching),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            episodes: build_episodes(425_998, 24, 16, 20, Some(17), "药屋少女的呢喃"),
        },
        BangumiSubject {
            id: 328_609,
            name: "ぼっち・ざ・ろっく！".into(),
            name_cn: "孤独摇滚！".into(),
            summary: "极度社恐的吉他少女后藤一里加入结束乐队，在下北泽的舞台上奏响青春。".into(),
            score: 8.4,
            rank: Some(52),
            air_date: "2022-10-08".into(),
            air_day: Some(AirDay::Sunday),
            air_time: Some("24:00".into()),
            total_episodes: 12,
            aired_episodes: 12,
            watched_episodes: 9,
            season_number: 1,
            studio: Some("CloverWorks".into()),
            tags: vec!["音乐".into(), "喜剧".into(), "日常".into(), "治愈".into()],
            images: SubjectImages {
                poster_url: "poster://328609".into(),
                backdrop_url: Some("backdrop://328609".into()),
                thumbnail_url: Some("thumb://328609".into()),
            },
            collection: Some(CollectionStatus::Watching),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            episodes: build_episodes(328_609, 12, 9, 12, Some(10), "孤独摇滚！"),
        },
        BangumiSubject {
            id: 431_767,
            name: "ガールズバンドクライ".into(),
            name_cn: "哭泣少女乐队".into(),
            summary: "辍学来到东京的井芹仁菜与怀抱伤痛的少女们以摇滚呐喊对抗世界的妥协。".into(),
            score: 8.3,
            rank: Some(78),
            air_date: "2024-04-05".into(),
            air_day: Some(AirDay::Friday),
            air_time: Some("24:30".into()),
            total_episodes: 13,
            aired_episodes: 13,
            watched_episodes: 4,
            season_number: 1,
            studio: Some("东映动画".into()),
            tags: vec!["音乐".into(), "原创".into(), "剧情".into()],
            images: SubjectImages {
                poster_url: "poster://431767".into(),
                backdrop_url: Some("backdrop://431767".into()),
                thumbnail_url: Some("thumb://431767".into()),
            },
            collection: Some(CollectionStatus::OnHold),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            episodes: build_episodes(431_767, 13, 4, 13, None, "哭泣少女乐队"),
        },
        BangumiSubject {
            id: 454_684,
            name: "チ。―地球の運動について―".into(),
            name_cn: "地。-关于地球的运动-".into(),
            summary: "15 世纪欧洲，数代追寻真理之人甘冒火刑之险守护日心说的火种。".into(),
            score: 8.6,
            rank: Some(23),
            air_date: "2024-10-05".into(),
            air_day: Some(AirDay::Monday),
            air_time: Some("23:45".into()),
            total_episodes: 25,
            aired_episodes: 14,
            watched_episodes: 0,
            season_number: 1,
            studio: Some("MADHOUSE".into()),
            tags: vec!["历史".into(), "剧情".into(), "科幻".into()],
            images: SubjectImages {
                poster_url: "poster://454684".into(),
                backdrop_url: Some("backdrop://454684".into()),
                thumbnail_url: Some("thumb://454684".into()),
            },
            collection: Some(CollectionStatus::Wish),
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            episodes: build_episodes(454_684, 25, 0, 14, None, "关于地球的运动"),
        },
    ];
    catalog.subjects.extend(extra_subjects);

    // Ensure all 7 days have schedule buckets so the Mon-Sun calendar never feels broken.
    let extra_schedule = vec![
        ScheduleDay {
            day: AirDay::Monday,
            items: vec![ScheduleEntry {
                subject_id: 454_684,
                title: "チ。―地球の運動について―".into(),
                title_cn: "地。-关于地球的运动-".into(),
                poster_url: "poster://454684".into(),
                air_time: "23:45".into(),
                latest_episode: 14,
                score: 8.6,
                has_source: true,
                best_fansub: Some("LoliHouse".into()),
            }],
        },
        ScheduleDay {
            day: AirDay::Tuesday,
            items: vec![ScheduleEntry {
                subject_id: 425_998,
                title: "薬屋のひとりごと".into(),
                title_cn: "药屋少女的呢喃".into(),
                poster_url: "poster://425998".into(),
                air_time: "22:00".into(),
                latest_episode: 20,
                score: 8.5,
                has_source: true,
                best_fansub: Some("Nekomoe kissaten".into()),
            }],
        },
        ScheduleDay {
            day: AirDay::Wednesday,
            items: vec![ScheduleEntry {
                subject_id: 328_609,
                title: "ぼっち・ざ・ろっく！".into(),
                title_cn: "孤独摇滚！".into(),
                poster_url: "poster://328609".into(),
                air_time: "23:30".into(),
                latest_episode: 12,
                score: 8.4,
                has_source: true,
                best_fansub: Some("VCB-Studio".into()),
            }],
        },
        ScheduleDay {
            day: AirDay::Sunday,
            items: vec![ScheduleEntry {
                subject_id: 328_609,
                title: "ぼっち・ざ・ろっく！".into(),
                title_cn: "孤独摇滚！".into(),
                poster_url: "poster://328609".into(),
                air_time: "24:00".into(),
                latest_episode: 12,
                score: 8.4,
                has_source: true,
                best_fansub: Some("LoliHouse".into()),
            }],
        },
    ];
    for extra in extra_schedule {
        if let Some(existing) = catalog.schedule.iter_mut().find(|d| d.day == extra.day) {
            existing.items.extend(extra.items);
        } else {
            catalog.schedule.push(extra);
        }
    }
    // Also add Girls Band Cry & Apothecary Diaries to Friday/Saturday so Friday's "今日放送" has 3 rich rows.
    if let Some(fri) = catalog
        .schedule
        .iter_mut()
        .find(|d| d.day == AirDay::Friday)
    {
        fri.items.push(ScheduleEntry {
            subject_id: 431_767,
            title: "ガールズバンドクライ".into(),
            title_cn: "哭泣少女乐队".into(),
            poster_url: "poster://431767".into(),
            air_time: "24:30".into(),
            latest_episode: 13,
            score: 8.3,
            has_source: true,
            best_fansub: Some("Nekomoe kissaten".into()),
        });
        fri.items.push(ScheduleEntry {
            subject_id: 425_998,
            title: "薬屋のひとりごと".into(),
            title_cn: "药屋少女的呢喃".into(),
            poster_url: "poster://425998".into(),
            air_time: "24:55".into(),
            latest_episode: 20,
            score: 8.5,
            has_source: true,
            best_fansub: Some("LoliHouse".into()),
        });
    }
    if let Some(sat) = catalog
        .schedule
        .iter_mut()
        .find(|d| d.day == AirDay::Saturday)
    {
        sat.items.push(ScheduleEntry {
            subject_id: 425_998,
            title: "薬屋のひとりごと".into(),
            title_cn: "药屋少女的呢喃".into(),
            poster_url: "poster://425998".into(),
            air_time: "24:55".into(),
            latest_episode: 20,
            score: 8.5,
            has_source: true,
            best_fansub: Some("LoliHouse".into()),
        });
    }
    catalog.schedule.sort_by_key(|d| d.day.iso_weekday());

    // Add one more high-quality online/HLS fallback source to demonstrate dual-source ranking.
    catalog.sources.push(MediaSourceItem {
        id: "nyaa-frieren-09-nekomoe".into(),
        provider: "Nyaa".into(),
        title:
            "[Nekomoe kissaten] 葬送的芙莉莲 / Sousou no Frieren - 09 [1080p][JPSC][HEVC 10bit].mkv"
                .into(),
        protocol: SourceProtocol::BitTorrent,
        uri: "magnet:?xt=urn:btih:22334455667788990011aabbccddeeff22334455".into(),
        info_hash: Some("22334455667788990011aabbccddeeff22334455".into()),
        fansub_group: Some("Nekomoe kissaten".into()),
        episode: Some(9.0),
        resolution: Some("1080p".into()),
        video_codec: Some("HEVC".into()),
        subtitle_tags: vec!["CHS".into(), "JP".into()],
        file_size_bytes: Some(598_420_000),
        seeders: Some(72),
        leechers: Some(9),
        published_at: Some("2025-10-18T17:05:00Z".into()),
        quality_score: 91,
        score_reasons: vec![
            "偏好字幕组 +30".into(),
            "1080p HEVC 10-bit +22".into(),
            "简日双语字幕 +20".into(),
            "活跃做种 +19".into(),
        ],
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: Some(2),
        tags: Vec::new(),
    });
    catalog.sources.push(MediaSourceItem {
        id: "hls-frieren-09-cdn".into(),
        provider: "在线源".into(),
        title: "葬送的芙莉莲 第 09 话 [1080P 高码率 HLS 秒播线]".into(),
        protocol: SourceProtocol::Hls,
        uri: "https://stream.anineko.example/hls/400602/ep09/index.m3u8".into(),
        info_hash: None,
        fansub_group: Some("官方高码".into()),
        episode: Some(9.0),
        resolution: Some("1080p".into()),
        video_codec: Some("AVC".into()),
        subtitle_tags: vec!["CHS".into()],
        file_size_bytes: Some(382_000_000),
        seeders: None,
        leechers: None,
        published_at: Some("2025-10-18T15:05:00Z".into()),
        quality_score: 79,
        score_reasons: vec![
            "HLS 即开秒播 +18".into(),
            "1080p +20".into(),
            "简体字幕 +15".into(),
        ],
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: Some(1),
        tags: Vec::new(),
    });

    // Enrich speed history & piece_states on the primary download so the ECharts line chart
    // and BT Piece Map texture look crisp and realistic.
    if let Some(first_dl) = catalog.downloads.first_mut() {
        first_dl.speed_history = build_speed_history(8_420_000, 640_000);
        first_dl.piece_states = build_piece_states(160, 0.62, Some((92, 114)));
        first_dl.files.push(DownloadFileEntry {
            index: 1,
            relative_path:
                "[LoliHouse] Sousou no Frieren - 09 [WebRip 1080p HEVC-10bit AAC].sc.ass".into(),
            size_bytes: 148_200,
            downloaded_bytes: 148_200,
            priority: FilePriority::High,
            is_video: false,
            parsed_episode: Some(9.0),
        });
        first_dl.peers.push(PeerInfo {
            addr: "192.0.2.42:49210".into(),
            client: "Transmission 4.0.6".into(),
            progress: 1.0,
            download_bps: 1_840_000,
            upload_bps: 230_000,
            flags: "D U".into(),
        });
    }

    // Add 3 additional download tasks (Downloading Permanent, Completed, Paused)
    catalog.downloads.extend([
        DownloadTaskSnapshot {
            id: DownloadId::new("dl-apothecary-ep17"),
            name: "[Nekomoe kissaten] 药屋少女的呢喃 - 17 [1080p JPSC HEVC]".into(),
            backend: DownloadBackendKind::Librqbit,
            intent: StorageIntent::PermanentLibrary,
            state: DownloadState::Downloading,
            subject_id: Some(425_998),
            episode_number: Some(17.0),
            info_hash: Some("abcdef0123456789abcdef0123456789abcdef01".into()),
            source_uri: "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01".into(),
            save_dir: r"D:\Anime\_seeding".into(),
            hardlink_target: Some(
                r"D:\Anime\药屋少女的呢喃\Season 01\药屋少女的呢喃 - S01E17 [Nekomoe kissaten].mkv"
                    .into(),
            ),
            total_bytes: 612_400_000,
            downloaded_bytes: 281_704_000,
            uploaded_bytes: 24_100_000,
            download_bps: 4_280_000,
            upload_bps: 410_000,
            progress: 0.46,
            eta_secs: Some(77),
            ratio: 0.09,
            connected_peers: 26,
            connected_seeds: 14,
            total_pieces: 584,
            piece_length: 1_048_576,
            piece_states: build_piece_states(160, 0.46, None),
            files: vec![DownloadFileEntry {
                index: 0,
                relative_path: "[Nekomoe kissaten] Kusuriya no Hitorigoto - 17 [1080p][JPSC].mkv"
                    .into(),
                size_bytes: 612_400_000,
                downloaded_bytes: 281_704_000,
                priority: FilePriority::High,
                is_video: true,
                parsed_episode: Some(17.0),
            }],
            trackers: vec![TrackerInfo {
                url: "udp://tracker.opentrackr.org:1337/announce".into(),
                status: "Working".into(),
                peers: 74,
                seeders: Some(51),
                leechers: Some(23),
                last_announce_secs_ago: Some(25),
            }],
            peers: vec![PeerInfo {
                addr: "198.51.100.12:51413".into(),
                client: "qBittorrent 5.0.1".into(),
                progress: 1.0,
                download_bps: 2_650_000,
                upload_bps: 180_000,
                flags: "D U".into(),
            }],
            speed_history: build_speed_history(4_280_000, 410_000),
            stream_url: None,
            error_message: None,
            created_at_unix: 1_760_812_000,
        },
        DownloadTaskSnapshot {
            id: DownloadId::new("dl-dungeon-ep06"),
            name: "[ANi] 迷宫饭 - 06 [1080P WEB-DL CHT].mp4".into(),
            backend: DownloadBackendKind::HttpSegmented,
            intent: StorageIntent::PermanentLibrary,
            state: DownloadState::Completed,
            subject_id: Some(395_490),
            episode_number: Some(6.0),
            info_hash: None,
            source_uri: "https://cdn.anineko.example/anime/dungeon-06.mp4".into(),
            save_dir: r"D:\Anime\迷宫饭\Season 01".into(),
            hardlink_target: Some(r"D:\Anime\迷宫饭\Season 01\迷宫饭 - S01E06 [ANi].mp4".into()),
            total_bytes: 472_190_000,
            downloaded_bytes: 472_190_000,
            uploaded_bytes: 0,
            download_bps: 0,
            upload_bps: 0,
            progress: 1.0,
            eta_secs: Some(0),
            ratio: 0.0,
            connected_peers: 0,
            connected_seeds: 0,
            total_pieces: 64,
            piece_length: 7_377_968,
            piece_states: vec![PieceState::Downloaded; 160],
            files: vec![DownloadFileEntry {
                index: 0,
                relative_path: "迷宫饭 - S01E06 [ANi].mp4".into(),
                size_bytes: 472_190_000,
                downloaded_bytes: 472_190_000,
                priority: FilePriority::Normal,
                is_video: true,
                parsed_episode: Some(6.0),
            }],
            trackers: Vec::new(),
            peers: Vec::new(),
            speed_history: build_speed_history(0, 0),
            stream_url: None,
            error_message: None,
            created_at_unix: 1_760_600_000,
        },
        DownloadTaskSnapshot {
            id: DownloadId::new("dl-bocchi-batch"),
            name: "[VCB-Studio] 孤独摇滚！BDRip 1080p 10-bit 合集 (01-12)".into(),
            backend: DownloadBackendKind::Librqbit,
            intent: StorageIntent::PermanentLibrary,
            state: DownloadState::Paused,
            subject_id: Some(328_609),
            episode_number: Some(10.0),
            info_hash: Some("99887766554433221100ffeeddccbbaa99887766".into()),
            source_uri: "magnet:?xt=urn:btih:99887766554433221100ffeeddccbbaa99887766".into(),
            save_dir: r"D:\Anime\_seeding".into(),
            hardlink_target: Some(
                r"D:\Anime\孤独摇滚！\Season 01\孤独摇滚！ - S01E10 [VCB-Studio].mkv".into(),
            ),
            total_bytes: 8_420_000_000,
            downloaded_bytes: 2_357_600_000,
            uploaded_bytes: 412_000_000,
            download_bps: 0,
            upload_bps: 0,
            progress: 0.28,
            eta_secs: None,
            ratio: 0.17,
            connected_peers: 0,
            connected_seeds: 0,
            total_pieces: 2048,
            piece_length: 4_194_304,
            piece_states: build_piece_states(160, 0.28, None),
            files: vec![
                DownloadFileEntry {
                    index: 0,
                    relative_path: "[VCB-Studio] Bocchi the Rock! [10][Ma10p_1080p].mkv".into(),
                    size_bytes: 712_000_000,
                    downloaded_bytes: 712_000_000,
                    priority: FilePriority::High,
                    is_video: true,
                    parsed_episode: Some(10.0),
                },
                DownloadFileEntry {
                    index: 1,
                    relative_path: "[VCB-Studio] Bocchi the Rock! [11][Ma10p_1080p].mkv".into(),
                    size_bytes: 698_000_000,
                    downloaded_bytes: 185_000_000,
                    priority: FilePriority::Normal,
                    is_video: true,
                    parsed_episode: Some(11.0),
                },
            ],
            trackers: vec![TrackerInfo {
                url: "http://t.acg.rip:6699/announce".into(),
                status: "Paused".into(),
                peers: 48,
                seeders: Some(39),
                leechers: Some(9),
                last_announce_secs_ago: Some(310),
            }],
            peers: Vec::new(),
            speed_history: build_speed_history(0, 0),
            stream_url: None,
            error_message: None,
            created_at_unix: 1_760_500_000,
        },
    ]);

    // Add more local library entries (both permanent NTFS hardlinks & stream cache).
    catalog.library.extend([
        LibraryEntry {
            id: "lib-dungeon-s01e06".into(),
            subject_id: Some(395_490),
            subject_title: "迷宫饭".into(),
            season: 1,
            episode: Some(6.0),
            fansub_group: Some("ANi".into()),
            file_path: r"D:\Anime\迷宫饭\Season 01\迷宫饭 - S01E06 [ANi].mp4".into(),
            source_seed_path: Some(r"D:\Anime\_seeding\[ANi] Dungeon Meshi - 06.mp4".into()),
            is_hardlinked: true,
            intent: StorageIntent::PermanentLibrary,
            size_bytes: 472_190_000,
            added_at_unix: 1_760_601_000,
            last_accessed_unix: 1_760_811_000,
        },
        LibraryEntry {
            id: "lib-frieren-cache-ep09".into(),
            subject_id: Some(400_602),
            subject_title: "葬送的芙莉莲".into(),
            season: 1,
            episode: Some(9.0),
            fansub_group: Some("LoliHouse".into()),
            file_path: r"C:\Users\Demo\AppData\Local\Anineko\stream_cache\frieren-ep09.mkv".into(),
            source_seed_path: None,
            is_hardlinked: false,
            intent: StorageIntent::StreamCache,
            size_bytes: 542_183_424,
            added_at_unix: 1_760_800_000,
            last_accessed_unix: 1_760_820_000,
        },
        LibraryEntry {
            id: "lib-apothecary-s01e16".into(),
            subject_id: Some(425_998),
            subject_title: "药屋少女的呢喃".into(),
            season: 1,
            episode: Some(16.0),
            fansub_group: Some("Nekomoe kissaten".into()),
            file_path:
                r"D:\Anime\药屋少女的呢喃\Season 01\药屋少女的呢喃 - S01E16 [Nekomoe kissaten].mkv"
                    .into(),
            source_seed_path: Some(
                r"D:\Anime\_seeding\[Nekomoe kissaten] Kusuriya no Hitorigoto - 16.mkv".into(),
            ),
            is_hardlinked: true,
            intent: StorageIntent::PermanentLibrary,
            size_bytes: 589_000_000,
            added_at_unix: 1_760_700_000,
            last_accessed_unix: 1_760_790_000,
        },
        LibraryEntry {
            id: "lib-makeine-s01e12".into(),
            subject_id: Some(464_376),
            subject_title: "败犬女主太多了！".into(),
            season: 1,
            episode: Some(12.0),
            fansub_group: Some("Sakurato".into()),
            file_path:
                r"D:\Anime\败犬女主太多了！\Season 01\败犬女主太多了！ - S01E12 [Sakurato].mkv"
                    .into(),
            source_seed_path: Some(
                r"D:\Anime\_seeding\[Sakurato] Make Heroine ga Oosugiru! [12][HEVC-10bit 1080p].mkv"
                    .into(),
            ),
            is_hardlinked: true,
            intent: StorageIntent::PermanentLibrary,
            size_bytes: 564_120_000,
            added_at_unix: 1_760_650_000,
            last_accessed_unix: 1_760_780_000,
        },
        LibraryEntry {
            id: "lib-dandadan-s01e01".into(),
            subject_id: Some(467_461),
            subject_title: "胆大党".into(),
            season: 1,
            episode: Some(1.0),
            fansub_group: Some("ANi".into()),
            file_path: r"D:\Anime\胆大党\Season 01\胆大党 - S01E01 [ANi].mp4".into(),
            source_seed_path: Some(r"D:\Anime\_seeding\[ANi] DAN DA DAN - 01 [1080P].mp4".into()),
            is_hardlinked: true,
            intent: StorageIntent::PermanentLibrary,
            size_bytes: 492_800_000,
            added_at_unix: 1_760_640_000,
            last_accessed_unix: 1_760_775_000,
        },
        LibraryEntry {
            id: "lib-gbc-s01e04".into(),
            subject_id: Some(431_767),
            subject_title: "哭泣少女乐队".into(),
            season: 1,
            episode: Some(4.0),
            fansub_group: Some("Nekomoe kissaten".into()),
            file_path:
                r"D:\Anime\哭泣少女乐队\Season 01\哭泣少女乐队 - S01E04 [Nekomoe kissaten].mkv"
                    .into(),
            source_seed_path: Some(
                r"D:\Anime\_seeding\[Nekomoe kissaten] Girls Band Cry - 04 [1080p HEVC].mkv".into(),
            ),
            is_hardlinked: true,
            intent: StorageIntent::PermanentLibrary,
            size_bytes: 548_300_000,
            added_at_unix: 1_760_630_000,
            last_accessed_unix: 1_760_770_000,
        },
    ]);

    catalog
}

/// Deterministic 70-day Bangumi check-in activity dataset for `CalendarHeatmap`.
#[must_use]
pub fn demo_activity_heatmap() -> Vec<ActivityDay> {
    let mut out = Vec::with_capacity(70);
    // 2026-09-01 through 2026-11-09 (70 consecutive days).
    let days_in_month = [(9u32, 30u32), (10, 31), (11, 9)];
    let mut idx: u32 = 0;
    for (month, count) in days_in_month {
        for day in 1..=count {
            let value = match (idx * 7 + day * 3) % 11 {
                0..=3 => 0.0,
                4..=6 => 1.0,
                7..=8 => 2.0,
                9 => 3.0,
                _ => 5.0,
            };
            out.push(ActivityDay {
                date: format!("2026-{month:02}-{day:02}"),
                episodes_watched: value,
            });
            idx += 1;
        }
    }
    out
}

fn build_episodes(
    subject_id: u64,
    total: u32,
    watched: u32,
    aired: u32,
    cached_ep: Option<u32>,
    cn_prefix: &str,
) -> Vec<EpisodeInfo> {
    const CHAPTER_SUBTITLES: [&str; 12] = [
        "序章与邂逅",
        "微风起于彼岸",
        "夏夜的回响",
        "失落与重逢",
        "星光下的誓言",
        "未竟的约定",
        "雨后晴空",
        "转折之刻",
        "各自的答卷",
        "前行之路",
        "拂晓之前",
        "新的旅程",
    ];
    (1..=total)
        .map(|ep| {
            let status = if ep <= watched {
                EpisodeStatus::Watched
            } else if Some(ep) == cached_ep {
                EpisodeStatus::Cached
            } else if ep <= aired {
                EpisodeStatus::Unwatched
            } else {
                EpisodeStatus::Unaired
            };
            let subtitle = CHAPTER_SUBTITLES[((ep - 1) as usize) % CHAPTER_SUBTITLES.len()];
            EpisodeInfo {
                id: subject_id * 100 + u64::from(ep),
                subject_id,
                number: ep as f32,
                sort_order: ep,
                name: format!("Episode {ep:02}"),
                name_cn: subtitle.into(),
                air_date: Some(format!("2025-10-{:02}", ((ep * 2) % 28).max(1))),
                duration_secs: Some(1440),
                thumbnail_url: None,
                status,
                download_progress: None,
                local_path: (status == EpisodeStatus::Cached).then(|| {
                    format!(r"D:\Anime\{cn_prefix}\Season 01\{cn_prefix} - S01E{ep:02}.mkv")
                }),
                resume_position_secs: (Some(ep) == cached_ep).then_some(320.0),
            }
        })
        .collect()
}

fn build_piece_states(
    count: usize,
    progress: f32,
    stream_window: Option<(usize, usize)>,
) -> Vec<PieceState> {
    let completed = ((count as f32) * progress).round() as usize;
    (0..count)
        .map(|idx| {
            if let Some((w_start, w_end)) = stream_window
                && (w_start..w_end).contains(&idx)
            {
                return PieceState::StreamWindow;
            }
            if idx < 6 || idx + 4 >= count && progress > 0.5 || idx < completed {
                PieceState::Downloaded
            } else if idx < completed.saturating_add(12) && progress > 0.0 && progress < 1.0 {
                PieceState::Requested
            } else {
                PieceState::Missing
            }
        })
        .collect()
}

fn build_speed_history(target_dl: u64, target_ul: u64) -> Vec<SpeedSample> {
    const FACTORS_DL: [f64; 18] = [
        0.35, 0.48, 0.62, 0.58, 0.74, 0.85, 0.80, 0.92, 1.05, 0.96, 0.88, 1.02, 1.12, 1.04, 0.95,
        1.08, 0.98, 1.00,
    ];
    const FACTORS_UL: [f64; 18] = [
        0.40, 0.45, 0.52, 0.60, 0.70, 0.65, 0.82, 0.90, 0.88, 0.95, 1.05, 0.92, 0.85, 0.98, 1.04,
        0.96, 1.02, 1.00,
    ];
    (0..18)
        .map(|i| SpeedSample {
            timestamp_ms: (i as u64 + 1) * 2_000,
            download_bps: ((target_dl as f64) * FACTORS_DL[i]).round() as u64,
            upload_bps: ((target_ul as f64) * FACTORS_UL[i]).round() as u64,
        })
        .collect()
}
