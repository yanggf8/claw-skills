//! Reading persona-core's issue listing.

/// Pull `status=` for one issue out of `streams issues list` output.
///
/// The listing is one issue per line, `id=… status=… …`. Matching on
/// `"id={issue_id} "` with the trailing space matters: without it `id=abc`
/// prefix-matches `id=abcdef`.
pub fn status_of(listing: &str, issue_id: &str) -> Option<String> {
    let needle = format!("id={issue_id} ");
    listing
        .lines()
        .find(|line| line.starts_with(&needle))?
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix("status=").map(str::to_string))
}

/// An issue in one of these states needs no work this run.
pub fn already_done(status: Option<&str>) -> bool {
    matches!(status, Some("published") | Some("delivered"))
}

/// Whether this run must read the issue back to look for a reviewer veto.
///
/// Only `planned` is exempt. A freshly prepared issue is `planned` and has no
/// deliverable row, which `streams issues get` answers with a conflict (exit
/// 5) — every week's first run starts there — and [`veto_of`] needs `skipped`
/// anyway. A status missing from the listing is read back, not assumed clean:
/// skipping the check on a vetoed issue would publish it.
pub fn needs_veto_check(status: Option<&str>) -> bool {
    status != Some("planned")
}

/// Where an issue is read on the public site: `<base>/<stream>/<target_date>/`.
///
/// The site Worker (persona-core `workers/wealth-site-rs`) routes exactly this
/// shape, so the two must change together. A trailing slash on `base` is
/// tolerated so `--site-url https://host/` does not produce `//`.
pub fn issue_url(base: &str, stream: &str, target_date: &str) -> String {
    format!("{}/{stream}/{target_date}/", base.trim_end_matches('/'))
}

/// The stored veto on an issue, from `streams issues get <id>` output.
///
/// An issue is vetoed when it is `skipped` **and** its validation summary
/// opens with [`crate::review::VETO_MARKER`]. Both are required: a week
/// skipped for failing validation is retried as before. The veto lives in
/// exactly those two fields, so any change to either lifts it — that is the
/// owner's override, not a hole. The documented way is `update-body <id>
/// --reset`, which clears the summary and sets the issue back to `planned`;
/// a manual status change or a later explicit summary does the same.
pub fn veto_of(detail: &str) -> Option<String> {
    let field = |name: &str| {
        let prefix = format!("{name}: ");
        detail
            .lines()
            .find_map(|l| l.strip_prefix(prefix.as_str()))
            .map(str::trim)
    };
    let summary = field("validation_summary")?;
    (field("status")? == "skipped" && summary.starts_with(crate::review::VETO_MARKER))
        .then(|| summary.to_string())
}
