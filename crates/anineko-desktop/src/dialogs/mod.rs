pub(crate) mod bangumi;
pub(crate) mod bangumi_bind;
pub(crate) mod close_confirm;
pub(crate) mod delete_confirm;
pub(crate) mod download;
pub(crate) mod follow;
pub(crate) mod forms;
pub(crate) mod home_layout;
pub(crate) mod library;
pub(crate) mod local_episodes;
pub(crate) mod rss;
pub(crate) mod source;

pub(crate) use bangumi::{
    build_bangumi_dialog_body, build_bangumi_dialog_footer, build_merge_dialog_body,
    build_merge_dialog_footer,
};
pub(crate) use bangumi_bind::{build_bangumi_bind_dialog_body, build_bangumi_bind_dialog_footer};
pub(crate) use close_confirm::{
    build_close_confirm_dialog_body, build_close_confirm_dialog_footer,
};
pub(crate) use delete_confirm::build_delete_dialog_body;
pub(crate) use download::build_new_download_dialog;
pub(crate) use follow::{build_follow_dialog_body, build_follow_dialog_footer};
pub(crate) use forms::{BangumiForm, RssForm, SourceForm};
pub(crate) use home_layout::{build_home_layout_dialog_body, build_home_layout_dialog_footer};
pub(crate) use library::build_add_library_dialog;
pub(crate) use local_episodes::{
    build_local_episodes_dialog_body, build_local_episodes_dialog_footer,
};
pub(crate) use rss::{build_rss_dialog_body, build_rss_dialog_footer};
pub(crate) use source::{build_source_dialog_body, build_source_dialog_footer};
