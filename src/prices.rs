//! Model prices (yoagent bundles none since 0.28).
//!
//! Two tables. yobuild's own, built in ([`shipped`], `src/prices.json`): a
//! manifest's dollar budget is checked against it when the manifest is
//! read, offline. And the live one (models.dev), which `yobuild run`
//! fetches for a real model — through a cache file under yobuild's home,
//! at most once a day — and prices the run with, beside yobuild's own: a
//! model only the live table lists is billed at its rate there; one both
//! list at the higher of the two tables' rates, rate by rate and band by
//! band ([`higher`]). yobuild's own are checked by hand and set high on
//! purpose where a flat rate cannot say the bill (a peak rate, a price
//! after an introductory one, a long-context band), and the live table
//! knows when a vendor raised a price since: by either table's rates, a
//! budget stops a run early, never late. A fetch that fails with no
//! usable cache leaves the built-in table alone, and the run says so.
//!
//! A person's own table (`YOAGENT_PRICES`, yoagent's user layer) wins over
//! both, as before.

use std::path::Path;
use std::sync::OnceLock;

use yoagent::provider::prices::{global, PRICED_PROVIDERS};
use yoagent::provider::{CacheOptions, ContextTier, CostConfig, PriceSource, PriceTable};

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
/// its configuration is built: yobuild's own table with the live one's
/// entries where they apply ([`installed_over`]; fetched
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

/// The table to install and what to say: `own`, with the live table's
/// entry for each model `own` lacks, and for each both list the higher of
/// their rates ([`higher`]) in `own`'s entry; or `own` alone when the live
/// one could not be had (`Err`: why).
fn installed_over(
    own: &PriceTable,
    live: Result<&PriceTable, String>,
) -> (PriceTable, Option<String>) {
    match live {
        Ok(live) => {
            let mut table = own.clone();
            for (provider, id, entry) in live.iter() {
                let taken = match own.entry(provider, id) {
                    None => entry.clone(),
                    Some(mine) => {
                        let cost = higher(&mine.cost, &entry.cost);
                        if cost == mine.cost {
                            continue;
                        }
                        let mut both = mine.clone();
                        // A write rate above the input rate may have come in.
                        both.cache_write_at_input = false;
                        both.cost = cost;
                        both
                    }
                };
                // An entry the table refuses leaves yobuild's own.
                if let Err(error) = table.insert(provider, id, taken) {
                    tracing::warn!("the live price of {provider}/{id} is not taken: {error}");
                }
            }
            (table, None)
        }
        Err(error) => (
            own.clone(),
            Some(format!(
                "Prices: the live table could not be fetched ({error}): this run is priced from \
                 yobuild's own table, which may be out of date."
            )),
        ),
    }
}

/// One band's four rates, each as it is billed: a cache rate left at
/// zero bills at the band's input rate.
#[derive(Clone, Copy)]
struct Band {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
}

impl Band {
    fn billed(input: f64, output: f64, cache_read: f64, cache_write: f64) -> Band {
        let or_input = |rate: f64| if rate == 0.0 { input } else { rate };
        Band {
            input,
            output,
            cache_read: or_input(cache_read),
            cache_write: or_input(cache_write),
        }
    }

    /// The rates `cost` bills a prompt at: its base (`None`), or those of
    /// its last band that begins at or below `above` prompt tokens.
    fn of(cost: &CostConfig, above: Option<u64>) -> Band {
        let tier = above.and_then(|above| {
            cost.context_tiers
                .iter()
                .rfind(|t| t.above_prompt_tokens <= above)
        });
        match tier {
            Some(t) => Band::billed(
                t.input_per_million, t.output_per_million, t.cache_read_per_million,
                t.cache_write_per_million,
            ),
            None => Band::billed(
                cost.input_per_million, cost.output_per_million, cost.cache_read_per_million,
                cost.cache_write_per_million,
            ),
        }
    }

    fn higher(self, other: Band) -> Band {
        Band {
            input: self.input.max(other.input),
            output: self.output.max(other.output),
            cache_read: self.cache_read.max(other.cache_read),
            cache_write: self.cache_write.max(other.cache_write),
        }
    }
}

/// The higher of two tables' rates for one model: each rate, in each band
/// either of them has, the higher of what the two bill there. A prompt of
/// any size then costs no less than by either.
fn higher(own: &CostConfig, live: &CostConfig) -> CostConfig {
    let at = |above: Option<u64>| Band::of(own, above).higher(Band::of(live, above));
    let base = at(None);
    let mut cost = CostConfig::new(base.input, base.output)
        .with_cache_read(base.cache_read)
        .with_cache_write(base.cache_write);
    let mut bands: Vec<u64> = own
        .context_tiers
        .iter()
        .chain(&live.context_tiers)
        .map(|t| t.above_prompt_tokens)
        .collect();
    bands.sort_unstable();
    bands.dedup();
    for above in bands {
        let band = at(Some(above));
        cost = cost.with_context_tier(
            ContextTier::new(above, band.input, band.output)
                .with_cache_read(band.cache_read)
                .with_cache_write(band.cache_write),
        );
    }
    // Rates as `own` writes them where nothing is higher: its entry, with
    // what it says, is then kept as it is.
    match same_bill(own, &cost) {
        true => own.clone(),
        false => cost,
    }
}

/// Whether two configs bill every prompt alike: the same bands, each
/// rate as billed.
fn same_bill(a: &CostConfig, b: &CostConfig) -> bool {
    let bands = |c: &CostConfig| -> Vec<Option<u64>> {
        std::iter::once(None)
            .chain(c.context_tiers.iter().map(|t| Some(t.above_prompt_tokens)))
            .collect()
    };
    let rates = |c: &CostConfig, above| {
        let b = Band::of(c, above);
        [b.input, b.output, b.cache_read, b.cache_write]
    };
    let mut all = bands(a);
    all.extend(bands(b));
    all.into_iter()
        .all(|above| rates(a, above) == rates(b, above))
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
    fn a_model_both_tables_list_is_billed_at_the_higher_of_each_rate() {
        let own = table(
            r#"{"schema": 1, "providers": {"deepseek": {
                "lower": {"input": 3.0, "output": 4.0, "note": "ours"},
                "raised": {"input": 3.0, "output": 4.0},
                "mixed": {"input": 3.0, "output": 4.0},
                "equal": {"input": 3.0, "output": 4.0, "cache_read": 3.0, "note": "ours"},
                "cache": {"input": 3.0, "output": 4.0, "cache_read": 0.3, "cache_write": 3.0,
                          "cache_write_at_input": true},
                "banded": {"input": 3.0, "output": 4.0, "tiers": [
                    {"above_prompt_tokens": 200000, "input": 6.0, "output": 8.0}]},
                "ours-only": {"input": 3.0, "output": 4.0}}}}"#,
        );
        let live = table(
            r#"{"schema": 1, "providers": {"deepseek": {
                "lower": {"input": 1.5, "output": 2.0},
                "raised": {"input": 5.0, "output": 6.0},
                "mixed": {"input": 2.0, "output": 9.0},
                "equal": {"input": 3.0, "output": 4.0},
                "cache": {"input": 3.0, "output": 4.0, "cache_read": 0.6, "cache_write": 3.75},
                "banded": {"input": 5.0, "output": 4.0, "tiers": [
                    {"above_prompt_tokens": 100000, "input": 5.5, "output": 9.0}]},
                "theirs-only": {"input": 7.0, "output": 8.0}}}}"#,
        );
        let (both, said) = installed_over(&own, Ok(&live));
        assert_eq!(said, None);
        let cost = |id: &str| both.cost("deepseek", id).unwrap();
        let rates = |id: &str| (cost(id).input_per_million, cost(id).output_per_million);
        // A lower live rate (off-peak, introductory) is not taken: our
        // entry as it is, with what it says.
        assert_eq!(
            both.entry("deepseek", "lower"),
            own.entry("deepseek", "lower")
        );
        // The vendor raised it; and one rate up, one down: the higher of each.
        assert_eq!(rates("raised"), (5.0, 6.0));
        assert_eq!(rates("mixed"), (3.0, 9.0));
        // The same bill written another way (a cache rate at the input
        // rate, or left out) keeps our entry.
        assert_eq!(
            both.entry("deepseek", "equal"),
            own.entry("deepseek", "equal")
        );
        // Only the cache rates raised: taken, and the entry no longer says
        // its writes bill at the input rate.
        let cache = cost("cache");
        assert_eq!(
            (cache.cache_read_per_million, cache.cache_write_per_million),
            (0.6, 3.75)
        );
        assert!(
            !both
                .entry("deepseek", "cache")
                .unwrap()
                .cache_write_at_input
        );
        // Bands at different sizes: every band either has, each rate the
        // higher of what the two bill at that size.
        let banded = cost("banded");
        assert_eq!(rates("banded"), (5.0, 4.0));
        let tiers: Vec<(u64, f64, f64)> = banded
            .context_tiers
            .iter()
            .map(|t| {
                (
                    t.above_prompt_tokens, t.input_per_million, t.output_per_million,
                )
            })
            .collect();
        assert_eq!(tiers, [(100_000, 5.5, 9.0), (200_000, 6.0, 9.0)]);
        // A band's cache rates too, each as billed: left out, they bill
        // at that band's input rate in the table that has the band.
        let cached: Vec<(f64, f64)> = banded
            .context_tiers
            .iter()
            .map(|t| (t.cache_read_per_million, t.cache_write_per_million))
            .collect();
        assert_eq!(cached, [(5.5, 5.5), (6.0, 6.0)]);
        assert_eq!(rates("ours-only"), (3.0, 4.0));
        assert_eq!(rates("theirs-only"), (7.0, 8.0));
        assert_eq!(both.len(), 8);
    }

    #[test]
    fn the_built_in_table_under_itself_is_unchanged() {
        // Every shipped entry survives the merge with an equal live one:
        // none is rewritten, so none can fail the table's own checks.
        let own = shipped();
        let (both, _) = installed_over(own, Ok(own));
        for (provider, id, entry) in own.iter() {
            assert_eq!(both.entry(provider, id), Some(entry), "{provider}/{id}");
        }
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
