//! What this fork turns off in upstream's app (`docs/fork.md`).

use crate::error::{AppError, AppResult, ErrorKind};

/// Whether this build may ask upstream's server for a newer version. Off:
/// upstream's releases have no performance mode, so taking one would replace
/// this app with theirs. New versions come from an upstream sync and a build.
const SELF_UPDATE: bool = false;

/// Refuses an update check. Called by `update::ask_feed`, the one place that
/// contacts a feed; with no check there is never an update to download,
/// stage or install.
pub fn refuse_update_check() -> AppResult<()> {
    if SELF_UPDATE {
        return Ok(());
    }
    tracing::debug!("update check refused: this fork does not update itself");
    Err(AppError::new(
        ErrorKind::Internal,
        "This fork does not update itself: upstream’s releases have no performance mode.",
    ))
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "a failed lookup is the test failing")]
mod tests {
    use super::*;

    #[test]
    fn an_update_check_is_refused_and_says_why() {
        let refusal = refuse_update_check().expect_err("the fork must not check");
        assert!(refusal.to_string().contains("does not update itself"), "{refusal}");
    }

    /// `ask_feed` needs a running app, so the hook is checked in its source: a
    /// sync that loses the line would otherwise bring updates back unnoticed.
    #[test]
    fn every_feed_is_asked_through_the_refusal() {
        let source = include_str!("update.rs");
        let (_, asked) = source.split_once("async fn ask_feed(").expect("ask_feed is gone; find what contacts the feed now");
        let refused = asked.find("crate::fork::refuse_update_check()?").expect("ask_feed lost its FLX: hook");
        assert!(refused < asked.find(".check()").expect("ask_feed no longer checks"), "refused after the check");
        let (app, _) = source.split_once("\nmod tests {").expect("update.rs has no test module to leave out");
        assert_eq!(app.matches(".check()").count(), 1, "another place contacts a feed");
        assert_eq!(app.matches("feed_updater(").count(), 2, "feed_updater has a caller besides ask_feed");
    }
}
