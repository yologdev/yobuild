//! Model prices (yoagent bundles none since 0.28).
//!
//! Two tables. yobuild's own, built in ([`shipped`], `src/prices.json`): a
//! manifest's dollar budget is checked against it when the manifest is
//! read, offline. And the live one (models.dev), which `yobuild run`
//! fetches for a real model — through a cache file under yobuild's home,
//! at most once a day — and prices the run with, over yobuild's own: a
//! model the live table lists is billed at its rate there, any other at
//! the built-in one. A fetch that fails with no usable cache leaves the
//! built-in table alone, and the run says so.
//!
//! A person's own table (`YOAGENT_PRICES`, yoagent's user layer) wins over
//! both, as before.

use std::path::Path;
use std::sync::OnceLock;

use yoagent::provider::prices::{global, PRICED_PROVIDERS};
use yoagent::provider::{CacheOptions, PriceSource, PriceTable};

use crate::manifest::Model;

/// yobuild's own price table.
pub fn shipped() -> &'static PriceTable {
    static TABLE: OnceLock<PriceTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        PriceTable::from_json_str(include_str!("prices.json")).expect("src/prices.json is a table")
    })
}

/// Whether yoagent's constructors look this model's price up at all: a
/// provider it prices, at its own endpoint. Nothing is fetched for any
/// other (a local server, a custom endpoint).
fn looked_up(model: &Model) -> bool {
    PRICED_PROVIDERS.contains(&model.provider()) && model.base_url().is_none()
}

/// Install the prices a run of `model` is billed at, process-wide, before
/// its configuration is built: the live table over yobuild's own (fetched
/// through `cache`, a file), or yobuild's own alone when `cache` is `None`
/// or nothing could be fetched. The text, if any, is for the owner (a
/// Warning): the run is priced from the built-in table only.
pub(crate) async fn install(model: &Model, cache: Option<&Path>) -> Option<String> {
    if !looked_up(model) {
        return None;
    }
    let own = shipped();
    let Some(cache) = cache else {
        let _ = global::install_fetched(own.clone());
        return Some(
            "Prices: no cache folder to fetch the live table through: this run is priced from \
             yobuild's own table."
                .into(),
        );
    };
    let fetched =
        PriceTable::fetch_cached(&PriceSource::ModelsDev, cache, CacheOptions::new()).await;
    let live = match fetched
        .origin
        .fetch_error()
        .filter(|_| fetched.origin.is_unavailable())
    {
        Some(error) => Err(error.to_string()),
        None => Ok(&fetched.table),
    };
    let (table, said) = installed_over(own, live);
    let _ = global::install_fetched(table);
    said
}

/// The table to install and what to say: `own` with the live table's
/// entries over it, or `own` alone when the live one could not be had
/// (`Err`: why).
fn installed_over(
    own: &PriceTable,
    live: Result<&PriceTable, String>,
) -> (PriceTable, Option<String>) {
    match live {
        Ok(live) => (own.layered(live), None),
        Err(error) => (
            own.clone(),
            Some(format!(
                "Prices: the live table could not be fetched ({error}): this run is priced from \
                 yobuild's own table, which may be out of date."
            )),
        ),
    }
}

/// Where the live table is cached under yobuild's home.
pub(crate) fn cache_in(home: &Path) -> std::path::PathBuf {
    home.join("cache").join("prices.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(json: &str) -> PriceTable {
        PriceTable::from_json_str(json).unwrap()
    }

    #[test]
    fn the_built_in_table_reads_and_prices_the_starter_model() {
        let own = shipped();
        assert!(own.cost("deepseek", "deepseek-flash").is_some());
        assert!(own.len() > 20);
    }

    #[test]
    fn the_live_table_wins_and_the_built_in_one_fills_the_rest() {
        let own = table(
            r#"{"schema": 1, "providers": {"deepseek": {
                "a": {"input": 1.0, "output": 2.0}, "b": {"input": 3.0, "output": 4.0}}}}"#,
        );
        let live = table(
            r#"{"schema": 1, "providers": {"deepseek": {
                "a": {"input": 5.0, "output": 6.0}, "c": {"input": 7.0, "output": 8.0}}}}"#,
        );
        let (both, said) = installed_over(&own, Ok(&live));
        assert_eq!(said, None);
        assert_eq!(both.cost("deepseek", "a").unwrap().input_per_million, 5.0);
        assert_eq!(both.cost("deepseek", "b").unwrap().input_per_million, 3.0);
        assert_eq!(both.cost("deepseek", "c").unwrap().input_per_million, 7.0);
    }

    #[test]
    fn a_failed_fetch_keeps_the_built_in_table_and_says_so() {
        let own = table(
            r#"{"schema": 1, "providers": {"deepseek": {"a": {"input": 1.0, "output": 2.0}}}}"#,
        );
        let (kept, said) = installed_over(&own, Err("HTTP 503".into()));
        assert_eq!(kept.cost("deepseek", "a").unwrap().input_per_million, 1.0);
        let said = said.unwrap();
        assert!(
            said.starts_with("Prices: the live table could not be fetched ("),
            "{said}"
        );
        assert!(
            said.ends_with("yobuild's own table, which may be out of date."),
            "{said}"
        );
    }
}
