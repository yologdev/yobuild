//! Bring yobuild's own price table, `src/prices.json`, up to date (a
//! maintainer's tool; `cargo run --example update_prices -- <today>`, from
//! the repository's root).
//!
//! An entry already there is kept as it is: checked by hand against its
//! vendor's page, with its notes. What this adds is each model yoagent has
//! a preset for and the table lacks, at models.dev's rate as fetched now,
//! marked with today's date. It also says each kept entry whose rates
//! differ from models.dev's, for a person to look at, and removes nothing.
//! A preset models.dev does not list fails it, with the file left as it
//! was (a preset must be priced, or a manifest could give it no budget).

use yoagent::provider::{ModelConfig, PriceSource, PriceTable};

const FILE: &str = "src/prices.json";
const COMMENT: &str = "yobuild's own model prices, USD per million tokens, keyed by provider then model id: the table a manifest's budget is checked against when it is read (offline), and what a run is priced with for a model the live table (models.dev, fetched by `yobuild run`) does not list or when that cannot be fetched. Each entry was checked against its 'source' on its 'verified' date; `cargo run --example update_prices` adds the models yoagent gained presets for, from models.dev. A cache rate of 0 (or omitted) bills at the band's input rate.";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let today = std::env::args()
        .nth(1)
        .ok_or("give today's date (YYYY-MM-DD): cargo run --example update_prices -- 2026-12-27")?;
    let old = PriceTable::from_path(FILE)?;
    let live = PriceTable::fetch(&PriceSource::ModelsDev).await?;
    let mut table = old.clone();
    let mut missing = Vec::new();
    for config in ModelConfig::presets() {
        let (provider, id) = (&config.provider, &config.id);
        match (old.entry(provider, id), live.entry(provider, id)) {
            (Some(_), _) => {}
            (None, Some(live)) => {
                eprintln!("{provider}/{id}: added from models.dev");
                let entry = live
                    .clone()
                    .with_source("https://models.dev")
                    .with_verified(today.clone());
                table.insert(provider, id, entry)?;
            }
            (None, None) => missing.push(format!("{provider}/{id}")),
        }
    }
    for (provider, id, entry) in old.iter() {
        if let Some(live) = live.entry(provider, id).filter(|l| l.cost != entry.cost) {
            eprintln!(
                "{provider}/{id}: kept {:?}; models.dev says {:?}",
                entry.cost, live.cost
            );
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "no price found for: {} (nothing written)",
            missing.join(", ")
        )
        .into());
    }
    let mut json: serde_json::Value = serde_json::from_str(&table.to_json())?;
    json["comment"] = COMMENT.into();
    std::fs::write(FILE, serde_json::to_string_pretty(&json)? + "\n")?;
    Ok(())
}
