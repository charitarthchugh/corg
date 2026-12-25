//! The Costco US warehouses, which the form of a Warehouse Purchase offers.
//!
//! The list is `warehouses.tsv`, built into the program. It is rebuilt from
//! costco.com's public warehouse pages with `scripts/update-warehouses.mjs`.

use std::sync::LazyLock;

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Warehouse {
    /// The warehouse number, as a receipt prints it after the name.
    pub number: u32,
    /// What Costco calls the warehouse. Often its city, sometimes a
    /// neighbourhood or a mall.
    pub name: &'static str,
    pub city: &'static str,
    /// The state's two letters. Puerto Rico and the District of Columbia
    /// have theirs too.
    pub state: &'static str,
    /// How the warehouse is offered and recorded: "Kirkland, WA #8".
    pub label: String,
}

impl Warehouse {
    fn new(number: u32, name: &'static str, city: &'static str, state: &'static str) -> Self {
        // Costco adds the state to a name that two of its cities share:
        // "Everett WA" in Everett. That says nothing the city and state do
        // not.
        let own_name = name
            .strip_suffix(state)
            .map_or(name, str::trim_end)
            .to_owned();
        let label = if own_name.eq_ignore_ascii_case(city) {
            format!("{city}, {state} #{number}")
        } else {
            format!("{own_name} ({city}, {state}) #{number}")
        };
        Self {
            number,
            name,
            city,
            state,
            label,
        }
    }
}

static WAREHOUSES: LazyLock<Vec<Warehouse>> = LazyLock::new(|| {
    let mut warehouses: Vec<_> = include_str!("warehouses.tsv")
        .lines()
        .skip(1)
        .map(|line| {
            let mut fields = line.split('\t');
            let mut field = || fields.next().expect("a warehouse has four fields");
            let number = field().parse().expect("a warehouse number is a number");
            Warehouse::new(number, field(), field(), field())
        })
        .collect();
    warehouses.sort_by(|a, b| a.label.cmp(&b.label));
    warehouses
});

/// Every Costco US warehouse, in the order of their labels.
pub fn all() -> &'static [Warehouse] {
    &WAREHOUSES
}
