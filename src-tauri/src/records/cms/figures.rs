//! The comparison figures Nura keeps for each plan, and where each one comes from.
//!
//! Each figure names its file and the columns it reads. The columns are those of the CY2027 Landscape
//! file and the CY2027 PBP benefits dictionary. A later year is read with the same table, and a column
//! that is gone makes only its figure unknown. Adding a figure is one entry here with a test.
//!
//! Medical figures are stored only for Medicare Advantage and cost plans. A drug plan has none of them,
//! so it has no row for them. Drug figures of a plan without drug coverage are stored as not covered.

use serde::Serialize;

use super::landscape;

/// What a stored figure holds. Money is in cents, a percent in hundredths of a percent and a star
/// rating in tenths of a star.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Amount,
    AmountRange,
    Percent,
    PercentRange,
    Yes,
    No,
    /// The file says there is none, such as "Not Applicable" or no maximum.
    None,
    NotCovered,
    Stars,
    Unknown,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Amount => "amount",
            Self::AmountRange => "amount_range",
            Self::Percent => "percent",
            Self::PercentRange => "percent_range",
            Self::Yes => "yes",
            Self::No => "no",
            Self::None => "none",
            Self::NotCovered => "not_covered",
            Self::Stars => "stars",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub kind: Kind,
    pub low: Option<i64>,
    pub high: Option<i64>,
    /// How often an amount applies: `day`, `stay`, `month`, `3_months`, `6_months`, `year`, `2_years`,
    /// `3_years` or `other`.
    pub per: Option<&'static str>,
    /// Days of a hospital interval, such as `1-5`.
    pub days: Option<String>,
    /// Why a value is unknown, or what else to know about it.
    pub note: Option<&'static str>,
}

impl Value {
    fn of(kind: Kind) -> Self {
        Self { kind, low: None, high: None, per: None, days: None, note: None }
    }

    pub fn unknown(note: &'static str) -> Self {
        Self::of(Kind::Unknown).note(note)
    }

    pub fn none() -> Self {
        Self::of(Kind::None)
    }

    pub fn not_covered() -> Self {
        Self::of(Kind::NotCovered)
    }

    pub fn yes() -> Self {
        Self::of(Kind::Yes)
    }

    pub fn no() -> Self {
        Self::of(Kind::No)
    }

    pub fn amount(cents: i64) -> Self {
        Self { low: Some(cents), ..Self::of(Kind::Amount) }
    }

    pub fn stars(tenths: i64) -> Self {
        Self { low: Some(tenths), ..Self::of(Kind::Stars) }
    }

    /// A single value when both ends are the same.
    fn between(single: Kind, range: Kind, low: i64, high: i64) -> Self {
        if low == high {
            Self { low: Some(low), ..Self::of(single) }
        } else {
            Self { low: Some(low), high: Some(high), ..Self::of(range) }
        }
    }

    pub fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }

    fn per(mut self, per: Option<&'static str>) -> Self {
        self.per = per;
        self
    }

    /// Marks a "Not Applicable" none, so it doesn't read as $0.
    pub fn not_applicable(self) -> Self {
        if self.kind == Kind::None && self.note.is_none() { self.note("not_applicable") } else { self }
    }

    pub fn is_unknown(&self) -> bool {
        self.kind == Kind::Unknown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Landscape,
    /// A PBP file by its name without `.txt`.
    Pbp(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Any,
    /// Only Medicare Advantage and cost plans have it.
    Medical,
    /// Not covered when the plan has no drug coverage.
    Drug,
}

/// Values of one row by column name. A column that is absent reads as empty.
pub type Get<'a> = &'a dyn Fn(&str) -> &'a str;

pub struct Figure {
    pub key: &'static str,
    pub source: Source,
    pub columns: &'static [&'static str],
    /// Only the row with this value in this column, for files with several rows per plan.
    pub only: Option<(&'static str, &'static str)>,
    /// Columns read from the plan's row in a second PBP file, which `read` sees as part of the same
    /// row. A missing one reads as empty and doesn't make the figure unknown.
    pub extra: Option<(&'static str, &'static [&'static str])>,
    pub scope: Scope,
    pub read: fn(Get) -> Value,
}

/// Dollars as PBP writes them, such as `150.00`, in cents.
fn cents(text: &str) -> Option<i64> {
    super::dollars(text).flatten()
}

fn amount(text: &str) -> Value {
    cents(text).map_or_else(|| Value::unknown("unreadable"), Value::amount)
}

/// A range from a minimum and a maximum. A missing maximum means the minimum alone.
fn range(single: Kind, range: Kind, low: &str, high: &str) -> Value {
    match (cents(low), cents(high)) {
        (Some(low), None) => Value::between(single, range, low, low),
        (Some(low), Some(high)) if high >= low => Value::between(single, range, low, high),
        _ => Value::unknown("unreadable"),
    }
}

fn period(code: &str) -> Option<&'static str> {
    Some(match code {
        "1" => "3_years",
        "2" => "2_years",
        "3" => "year",
        "4" => "6_months",
        "5" => "3_months",
        "6" => "other",
        "7" => "month",
        _ => return None,
    })
}

/// A cost share with a yes or no for a copay and for a coinsurance, each with a minimum and maximum.
/// The copay wins when a plan has both. No copay and no coinsurance is $0.
fn cost_share(g: Get, prefix: &str) -> Value {
    let col = |name: &str| g(&format!("{prefix}_{name}"));
    let yes = |answer: &str| matches!(answer, "1" | "3");
    match (col("copay_yn"), col("coins_yn")) {
        (copay, coins) if yes(copay) => {
            let value =
                range(Kind::Amount, Kind::AmountRange, col("copay_amt_mc_min"), col("copay_amt_mc_max"));
            if yes(coins) { value.note("and_coinsurance") } else { value }
        }
        (_, coins) if yes(coins) => {
            range(Kind::Percent, Kind::PercentRange, col("coins_pct_mc_min"), col("coins_pct_mc_max"))
        }
        ("2", "2") => Value::amount(0).note("no_cost_share"),
        _ => Value::unknown("not_answered"),
    }
}

macro_rules! cost_share {
    ($prefix:literal) => {
        &[
            concat!($prefix, "_copay_yn"),
            concat!($prefix, "_copay_amt_mc_min"),
            concat!($prefix, "_copay_amt_mc_max"),
            concat!($prefix, "_coins_yn"),
            concat!($prefix, "_coins_pct_mc_min"),
            concat!($prefix, "_coins_pct_mc_max"),
        ]
    };
}

/// The in-network medical deductible. HMOs answer the in-network question and PPOs the annual one.
fn deductible(g: Get) -> Value {
    // "Charges the Medicare-defined Part B deductible" gives no amount in the file.
    match (g("pbp_d_inn_deduct_yn"), g("pbp_d_comb_deduct_yn"), g("pbp_d_ann_deduct_yn")) {
        ("1", _, _) if g("pbp_d_inn_deduct_partb_yn") == "1" => Value::unknown("medicare_defined"),
        ("1", _, _) => amount(g("pbp_d_inn_deduct_amt")),
        (_, "1", _) if g("pbp_d_comb_deduct_partb_yn") == "1" => Value::unknown("medicare_defined"),
        (_, "1", _) => amount(g("pbp_d_comb_deduct_amt")),
        ("2", _, _) => Value::amount(0).note("no_deductible"),
        (_, _, "1") => match g("pbp_d_ann_deduct_amt_type") {
            "4" => amount(g("pbp_d_ann_deduct_amt")),
            "1" | "2" | "3" => Value::unknown("medicare_defined"),
            _ => Value::unknown("not_answered"),
        },
        (_, _, "2") => Value::amount(0).note("no_deductible"),
        _ => Value::unknown("not_answered"),
    }
}

/// Plan types, from `pbp_a_plan_type`, that cover nothing out of network: HMO, RFB HMO, MSA and
/// cost plans. They leave the out-of-network maximum questions blank.
fn in_network_only(g: Get) -> bool {
    matches!(g(PLAN_TYPE), "01" | "42" | "07" | "18" | "19")
}

/// A maximum out-of-pocket amount. A "no" means there is no maximum, so costs have no limit.
fn moop(g: Get, question: &str, column: &str) -> Value {
    match g(question) {
        "" if in_network_only(g) => Value::none().note("no_out_of_network"),
        "2" => Value::none().note("no_limit"),
        _ => amount_if(g, question, column),
    }
}

/// The combined in- and out-of-network maximum. Private fee-for-service plans, which have no
/// network, give theirs as the maximum for all services.
fn moop_combined(g: Get) -> Value {
    if g("pbp_d_comb_max_enr_amt_yn").is_empty() && matches!(g(PLAN_TYPE), "08" | "09") {
        return moop(g, "pbp_d_maxenr_oopc_yn", "pbp_d_maxenr_oopc_amt");
    }
    moop(g, "pbp_d_comb_max_enr_amt_yn", "pbp_d_comb_max_enr_amt")
}

/// A yes or no question followed by an amount.
fn amount_if(g: Get, question: &str, column: &str) -> Value {
    match g(question) {
        "1" => amount(g(column)),
        "2" => Value::none(),
        _ => Value::unknown("not_answered"),
    }
}

/// The first interval of a Medicare-covered hospital stay at the lowest tier.
fn hospital(g: Get) -> Value {
    let tiers =
        |v: Value| if g("pbp_b1a_cost_vary_tiers_yn") == "1" { v.note("varies_by_hospital") } else { v };
    let days = |v: Value, kind: &str| {
        let begin = g(&format!("pbp_b1a_{kind}_mcs_bgnd_int1_t1"));
        let end = g(&format!("pbp_b1a_{kind}_mcs_endd_int1_t1"));
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(begin) || !digits(end) {
            return Value::unknown("not_answered");
        }
        if v.is_unknown() {
            return v;
        }
        Value { days: Some(format!("{begin}-{end}")), per: Some("day"), ..v }
    };
    let value = match (g("pbp_b1a_copay_yn"), g("pbp_b1a_coins_yn")) {
        ("1", _) if g("pbp_b1a_mc_copay_cstshr_yn_t1") == "1" => Value::unknown("medicare_defined"),
        ("1", _) => match g("pbp_b1a_copay_mcs_int_num_t1") {
            "1" => amount(g("pbp_b1a_copay_mcs_amt_t1")).per(Some("stay")),
            "2" | "3" | "4" => days(amount(g("pbp_b1a_copay_mcs_amt_int1_t1")), "copay"),
            _ => Value::unknown("not_answered"),
        },
        (_, "1") if g("pbp_b1a_mc_coins_cstshr_yn_t1") == "1" => Value::unknown("medicare_defined"),
        (_, "1") => {
            let percent = |column| range(Kind::Percent, Kind::PercentRange, g(column), "");
            match g("pbp_b1a_coins_mcs_int_num_t1") {
                "1" => percent("pbp_b1a_coins_mcs_pct_t1").per(Some("stay")),
                "2" | "3" | "4" => days(percent("pbp_b1a_coins_mcs_pct_int1_t1"), "coins"),
                _ => Value::unknown("not_answered"),
            }
        }
        ("2", "2") => Value::amount(0).note("no_cost_share"),
        _ => Value::unknown("not_answered"),
    };
    if value.is_unknown() { value } else { tiers(value) }
}

fn drug_deductible(g: Get) -> Value {
    if g("mrx_drug_ben_yn") == "2" {
        return Value::not_covered();
    }
    // Defined standard and actuarially equivalent plans both use the Medicare-defined deductible.
    if matches!(g("mrx_benefit_type"), "1" | "2") {
        return Value::unknown("medicare_defined");
    }
    match g("mrx_alt_ded_charge") {
        "1" => Value::unknown("medicare_defined"),
        "2" => amount(g("mrx_alt_ded_amount")),
        "3" => Value::amount(0).note("no_deductible"),
        _ => Value::unknown("not_answered"),
    }
}

/// A 30-day supply at a preferred retail pharmacy, or at a standard one when the plan has no preferred.
fn tier(g: Get) -> Value {
    let pick = |copay: &str, coins: &str| match (g(copay), g(coins)) {
        ("", "") => None,
        ("", coins) => Some(range(Kind::Percent, Kind::PercentRange, coins, "")),
        (copay, _) => Some(amount(copay)),
    };
    pick("mrx_tier_rspfd_copay_1m", "mrx_tier_rspfd_coins_1m")
        .or_else(|| {
            pick("mrx_tier_rstd_copay_1m", "mrx_tier_rstd_coins_1m").map(|v| v.note("standard_retail"))
        })
        .unwrap_or_else(|| Value::unknown("not_answered"))
}

fn dental(g: Get) -> Value {
    let separate = g("pbp_b16c_maxplan_cmp_yn") == "1" && g("pbp_b16c_maxplan_cmp_type") == "2";
    let comprehensive = || {
        amount(g("pbp_b16c_maxplan_cmp_amt")).per(period(g("pbp_b16c_maxplan_cmp_per"))).note("comprehensive")
    };
    match g("pbp_b16b_maxplan_pv_yn") {
        "1" => {
            let value = amount(g("pbp_b16b_maxplan_pv_amt")).per(period(g("pbp_b16b_maxplan_pv_per")));
            if separate { value.note("comprehensive_separate") } else { value }
        }
        "2" if separate => comprehensive(),
        "2" => Value::none().note("no_limit"),
        "" if separate => comprehensive(),
        // Every routine dental question is blank: the plan has only Medicare-covered dental.
        "" if g("pbp_b16c_maxplan_cmp_yn").is_empty() => Value::not_covered(),
        "" if g("pbp_b16c_maxplan_cmp_yn") == "2" => Value::none().note("no_limit"),
        _ => Value::unknown("not_answered"),
    }
}

fn eyewear(g: Get) -> Value {
    match g("pbp_b17b_bendesc_yn") {
        "2" => Value::not_covered(),
        "1" if g("pbp_b17b_comb_maxplan_yn") == "1" => {
            amount(g("pbp_b17b_comb_maxplan_amt")).per(period(g("pbp_b17b_comb_maxplan_per")))
        }
        "1" if g("pbp_b17b_maxplan_type") == "1" => Value::yes().note("with_eye_exams"),
        "1" if g("pbp_b17b_maxplan_yn") == "2" => Value::yes().note("no_limit"),
        "1" => Value::yes().note("separate_limits"),
        _ => Value::unknown("not_answered"),
    }
}

fn hearing_aids(g: Get) -> Value {
    match g("pbp_b18b_bendesc_yn") {
        "2" => Value::not_covered(),
        "1" if g("pbp_b18b_maxplan_yn") == "1" && !g("pbp_b18b_maxplan_amt").is_empty() => {
            let value = amount(g("pbp_b18b_maxplan_amt")).per(period(g("pbp_b18b_maxplan_per")));
            if g("pbp_b18b_maxplan_perear") == "1" { value.note("per_ear") } else { value }
        }
        "1" => Value::yes(),
        _ => Value::unknown("not_answered"),
    }
}

/// The combined benefit groups of `pbp_Section_D`: the categories in each, and the maximum the
/// plan pays for the group as a whole.
const GROUPS: &[&str] = &[
    "pbp_d_combo_nmc_cats_1",
    "pbp_d_combo_max_plan_ben_yn_1",
    "pbp_d_combo_max_plan_ben_amt_1",
    "pbp_d_combo_max_plan_period_1",
    "pbp_d_combo_nmc_cats_2",
    "pbp_d_combo_max_plan_ben_yn_2",
    "pbp_d_combo_max_plan_ben_amt_2",
    "pbp_d_combo_max_plan_period_2",
    "pbp_d_combo_nmc_cats_3",
    "pbp_d_combo_max_plan_ben_yn_3",
    "pbp_d_combo_max_plan_ben_amt_3",
    "pbp_d_combo_max_plan_period_3",
    "pbp_d_combo_nmc_cats_4",
    "pbp_d_combo_max_plan_ben_yn_4",
    "pbp_d_combo_max_plan_ben_amt_4",
    "pbp_d_combo_max_plan_period_4",
    "pbp_d_combo_nmc_cats_5",
    "pbp_d_combo_max_plan_ben_yn_5",
    "pbp_d_combo_max_plan_ben_amt_5",
    "pbp_d_combo_max_plan_period_5",
];

/// The maximum of the combined group that holds a category, such as `13b`, when it has one.
fn shared(g: Get, category: &str) -> Option<Value> {
    (1..=5).find_map(|n| {
        let listed = g(&format!("pbp_d_combo_nmc_cats_{n}")).split(';').any(|c| c.trim() == category);
        (listed && g(&format!("pbp_d_combo_max_plan_ben_yn_{n}")) == "1").then(|| {
            amount(g(&format!("pbp_d_combo_max_plan_ben_amt_{n}")))
                .per(period(g(&format!("pbp_d_combo_max_plan_period_{n}"))))
                .note("shared_with_other_benefits")
        })
    })
}

fn otc(g: Get) -> Value {
    match g("pbp_b13b_bendesc_otc") {
        "2" => Value::not_covered(),
        "1" if g("pbp_b13b_maxplan_yn") == "1" => {
            amount(g("pbp_b13b_maxplan_amt")).per(period(g("pbp_b13b_otc_maxplan_per")))
        }
        // No maximum of its own: the allowance is often shared with other benefits.
        "1" if g("pbp_b13b_maxplan_yn") == "2" => {
            shared(g, "13b").unwrap_or_else(|| Value::yes().note("no_limit"))
        }
        "1" => Value::yes(),
        _ => Value::unknown("not_answered"),
    }
}

fn fitness(g: Get) -> Value {
    match g("pbp_b14c_bendesc_yn") {
        "2" => Value::no(),
        "1" if g("pbp_b14c_bendesc_ehc").split(';').any(|c| c.trim() == "14c4") => Value::yes(),
        "1" => Value::no(),
        _ => Value::unknown("not_answered"),
    }
}

/// The Landscape column that says whether a plan covers drugs.
pub const DRUGS: &str = "Part D Coverage Indicator";
/// The plan type code, which every PBP file has.
const PLAN_TYPE: &str = "pbp_a_plan_type";

/// Every stored figure, in the order the comparison shows them.
pub const FIGURES: &[Figure] = &[
    Figure {
        key: "premium_total",
        source: Source::Landscape,
        columns: &[
            "Monthly Consolidated Premium (Part C + D)",
            DRUGS,
            "Part C Premium",
            "Part D Total Premium",
            landscape::CATEGORY,
        ],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: landscape::total_premium,
    },
    Figure {
        key: "premium_c",
        source: Source::Landscape,
        columns: &["Part C Premium"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::money(g("Part C Premium")),
    },
    Figure {
        key: "premium_d",
        source: Source::Landscape,
        columns: &["Part D Total Premium"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::money(g("Part D Total Premium")),
    },
    Figure {
        key: "part_b_reduction",
        source: Source::Pbp("pbp_Section_D"),
        columns: &["pbp_d_mco_pay_reduct_yn", "pbp_d_mco_pay_reduct_amt"],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| amount_if(g, "pbp_d_mco_pay_reduct_yn", "pbp_d_mco_pay_reduct_amt").per(Some("month")),
    },
    Figure {
        key: "deductible",
        source: Source::Pbp("pbp_Section_D"),
        columns: &[
            "pbp_d_inn_deduct_yn",
            "pbp_d_inn_deduct_partb_yn",
            "pbp_d_inn_deduct_amt",
            "pbp_d_comb_deduct_yn",
            "pbp_d_comb_deduct_partb_yn",
            "pbp_d_comb_deduct_amt",
            "pbp_d_ann_deduct_yn",
            "pbp_d_ann_deduct_amt_type",
            "pbp_d_ann_deduct_amt",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: deductible,
    },
    Figure {
        key: "moop_in",
        source: Source::Landscape,
        columns: &["In-Network Maximum Out-of-Pocket (MOOP) Amount", landscape::CATEGORY],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: landscape::moop,
    },
    Figure {
        key: "moop_combined",
        source: Source::Pbp("pbp_Section_D"),
        columns: &[
            "pbp_d_comb_max_enr_amt_yn",
            "pbp_d_comb_max_enr_amt",
            PLAN_TYPE,
            "pbp_d_maxenr_oopc_yn",
            "pbp_d_maxenr_oopc_amt",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: moop_combined,
    },
    Figure {
        key: "moop_out",
        source: Source::Pbp("pbp_Section_D"),
        columns: &["pbp_d_oon_max_enr_oopc_yn", "pbp_d_oon_max_enr_oopc_amt", PLAN_TYPE],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| moop(g, "pbp_d_oon_max_enr_oopc_yn", "pbp_d_oon_max_enr_oopc_amt"),
    },
    Figure {
        key: "copay_pcp",
        source: Source::Pbp("pbp_b7_health_prof"),
        columns: cost_share!("pbp_b7a"),
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| cost_share(g, "pbp_b7a"),
    },
    Figure {
        key: "copay_specialist",
        source: Source::Pbp("pbp_b7_health_prof"),
        columns: cost_share!("pbp_b7d"),
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| cost_share(g, "pbp_b7d"),
    },
    Figure {
        key: "copay_emergency",
        source: Source::Pbp("pbp_b4_emerg_urgent"),
        columns: cost_share!("pbp_b4a"),
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| cost_share(g, "pbp_b4a"),
    },
    Figure {
        key: "copay_urgent",
        source: Source::Pbp("pbp_b4_emerg_urgent"),
        columns: cost_share!("pbp_b4b"),
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: |g| cost_share(g, "pbp_b4b"),
    },
    Figure {
        key: "hospital_stay",
        source: Source::Pbp("pbp_b1a_inpat_hosp"),
        columns: &[
            "pbp_b1a_cost_vary_tiers_yn",
            "pbp_b1a_copay_yn",
            "pbp_b1a_mc_copay_cstshr_yn_t1",
            "pbp_b1a_copay_mcs_int_num_t1",
            "pbp_b1a_copay_mcs_amt_t1",
            "pbp_b1a_copay_mcs_amt_int1_t1",
            "pbp_b1a_copay_mcs_bgnd_int1_t1",
            "pbp_b1a_copay_mcs_endd_int1_t1",
            "pbp_b1a_coins_yn",
            "pbp_b1a_mc_coins_cstshr_yn_t1",
            "pbp_b1a_coins_mcs_int_num_t1",
            "pbp_b1a_coins_mcs_pct_t1",
            "pbp_b1a_coins_mcs_pct_int1_t1",
            "pbp_b1a_coins_mcs_bgnd_int1_t1",
            "pbp_b1a_coins_mcs_endd_int1_t1",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: hospital,
    },
    Figure {
        key: "drugs",
        source: Source::Landscape,
        columns: &[DRUGS],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::yes_no(g(DRUGS)),
    },
    Figure {
        key: "part_d_deductible",
        source: Source::Landscape,
        columns: &["Annual Part D Deductible Amount"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::money(g("Annual Part D Deductible Amount")).not_applicable(),
    },
    Figure {
        key: "drug_deductible",
        source: Source::Pbp("pbp_mrx"),
        columns: &["mrx_drug_ben_yn", "mrx_benefit_type", "mrx_alt_ded_charge", "mrx_alt_ded_amount"],
        only: None,
        extra: None,
        scope: Scope::Drug,
        read: drug_deductible,
    },
    tier_figure("tier_1", "1"),
    tier_figure("tier_2", "2"),
    tier_figure("tier_3", "3"),
    tier_figure("tier_4", "4"),
    tier_figure("tier_5", "5"),
    Figure {
        key: "dental_max",
        source: Source::Pbp("pbp_b16_dental"),
        columns: &[
            "pbp_b16b_maxplan_pv_yn",
            "pbp_b16b_maxplan_pv_amt",
            "pbp_b16b_maxplan_pv_per",
            "pbp_b16c_maxplan_cmp_yn",
            "pbp_b16c_maxplan_cmp_type",
            "pbp_b16c_maxplan_cmp_amt",
            "pbp_b16c_maxplan_cmp_per",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: dental,
    },
    Figure {
        key: "eyewear",
        source: Source::Pbp("pbp_b17_eye_exams_wear"),
        columns: &[
            "pbp_b17b_bendesc_yn",
            "pbp_b17b_maxplan_yn",
            "pbp_b17b_maxplan_type",
            "pbp_b17b_comb_maxplan_yn",
            "pbp_b17b_comb_maxplan_amt",
            "pbp_b17b_comb_maxplan_per",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: eyewear,
    },
    Figure {
        key: "hearing_aids",
        source: Source::Pbp("pbp_b18_hearing_exams_aids"),
        columns: &[
            "pbp_b18b_bendesc_yn",
            "pbp_b18b_maxplan_yn",
            "pbp_b18b_maxplan_amt",
            "pbp_b18b_maxplan_per",
            "pbp_b18b_maxplan_perear",
        ],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: hearing_aids,
    },
    Figure {
        key: "otc",
        source: Source::Pbp("pbp_b13_other_services"),
        columns: &[
            "pbp_b13b_bendesc_otc",
            "pbp_b13b_maxplan_yn",
            "pbp_b13b_maxplan_amt",
            "pbp_b13b_otc_maxplan_per",
        ],
        only: None,
        extra: Some(("pbp_Section_D", GROUPS)),
        scope: Scope::Medical,
        read: otc,
    },
    Figure {
        key: "fitness",
        source: Source::Pbp("pbp_b14_preventive"),
        columns: &["pbp_b14c_bendesc_yn", "pbp_b14c_bendesc_ehc"],
        only: None,
        extra: None,
        scope: Scope::Medical,
        read: fitness,
    },
    Figure {
        key: "stars_overall",
        source: Source::Landscape,
        columns: &["Overall Star Rating"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::stars(g("Overall Star Rating")),
    },
    Figure {
        key: "stars_c",
        source: Source::Landscape,
        columns: &["Part C Summary Star Rating"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::stars(g("Part C Summary Star Rating")),
    },
    Figure {
        key: "stars_d",
        source: Source::Landscape,
        columns: &["Part D Summary Star Rating"],
        only: None,
        extra: None,
        scope: Scope::Any,
        read: |g| landscape::stars(g("Part D Summary Star Rating")),
    },
];

/// The tier ID column picks the row. The plan must be in this file once for each tier it has.
pub const TIER: &str = "mrx_tier_id";

const fn tier_figure(key: &'static str, id: &'static str) -> Figure {
    Figure {
        key,
        source: Source::Pbp("pbp_mrx_tier"),
        columns: &[
            "mrx_tier_rspfd_copay_1m",
            "mrx_tier_rspfd_coins_1m",
            "mrx_tier_rstd_copay_1m",
            "mrx_tier_rstd_coins_1m",
        ],
        only: Some((TIER, id)),
        extra: None,
        scope: Scope::Drug,
        read: tier,
    }
}

/// The PBP files the figures read, each once.
pub fn pbp_files() -> Vec<&'static str> {
    let mut out = vec![];
    for figure in FIGURES {
        if let Source::Pbp(file) = figure.source
            && !out.contains(&file)
        {
            out.push(file);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn figure(key: &str) -> &'static Figure {
        FIGURES.iter().find(|f| f.key == key).unwrap()
    }

    /// Reads one figure from an invented row given as column and value pairs.
    fn read(key: &str, pairs: &[(&str, &str)]) -> Value {
        let figure = figure(key);
        let row: HashMap<&str, &str> = pairs.iter().copied().collect();
        for (column, _) in pairs {
            let extra = figure.extra.is_some_and(|(_, e)| e.contains(column));
            assert!(figure.columns.contains(column) || extra, "{key} does not list {column}");
        }
        let get = |c: &str| *row.get(c).unwrap_or(&"");
        (figure.read)(&get)
    }

    fn money(cents: i64) -> Value {
        Value::amount(cents)
    }

    #[test]
    fn every_figure_has_a_unique_key_and_its_own_columns() {
        let mut keys: Vec<_> = FIGURES.iter().map(|f| f.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), FIGURES.len());
        assert!(FIGURES.iter().all(|f| !f.columns.is_empty()));
        assert_eq!(pbp_files().len(), 11);
    }

    #[test]
    fn landscape_figures_read_money_stars_and_coverage() {
        let total = |pairs: &[(&str, &str)]| read("premium_total", pairs);
        let c = "Part C Premium";
        let d = "Part D Total Premium";
        let both = "Monthly Consolidated Premium (Part C + D)";
        assert_eq!(total(&[(both, "$45.10 "), (DRUGS, "Yes"), (c, "$20.00 "), (d, "$25.10 ")]), money(4510));
        assert_eq!(
            total(&[(both, "Not Applicable"), (DRUGS, "No"), (c, "$13.00 "), (d, "Not Applicable")]),
            money(1300)
        );
        let cat = landscape::CATEGORY;
        assert_eq!(
            total(&[
                (both, "Not Applicable"),
                (DRUGS, "Yes"),
                (cat, "PDP"),
                (c, "Not Applicable"),
                (d, "$6.30 ")
            ]),
            money(630)
        );
        // A cost plan without a Part C premium has no known total, whatever its Part D premium is.
        for d_premium in ["$90.60 ", "Not Applicable"] {
            let cost = [
                (both, "Not Applicable"),
                (DRUGS, "Yes"),
                (cat, "MA"),
                (c, "Not Applicable"),
                (d, d_premium),
            ];
            assert_eq!(total(&cost), Value::unknown("not_given"));
        }
        assert!(total(&[(both, ""), (DRUGS, "Yes"), (c, "$1.00 "), (d, "$1.00 ")]).is_unknown());
        assert_eq!(read("premium_c", &[(c, "$0.00 ")]), money(0));
        assert_eq!(
            read("part_d_deductible", &[("Annual Part D Deductible Amount", "Not Applicable")]),
            Value::none().note("not_applicable")
        );
        let moop = "In-Network Maximum Out-of-Pocket (MOOP) Amount";
        assert_eq!(read("moop_in", &[(moop, "$9,850.00 ")]), money(985_000));
        assert_eq!(read("moop_in", &[(moop, "Not Applicable"), (cat, "MA")]), Value::none().note("no_limit"));
        assert_eq!(
            read("moop_in", &[(moop, "Not Applicable"), (cat, "PDP")]),
            Value::none().note("not_applicable")
        );
        assert_eq!(read("stars_overall", &[("Overall Star Rating", "4.5")]), Value::stars(45));
        assert_eq!(
            read("stars_c", &[("Part C Summary Star Rating", "Plan Too New To Be Measured")]),
            Value::unknown("too_new")
        );
        assert_eq!(read("drugs", &[(DRUGS, "No")]), Value::no());
    }

    #[test]
    fn copays_coinsurance_and_ranges_are_read_in_network() {
        let pcp = |pairs: &[(&str, &str)]| read("copay_pcp", pairs);
        assert_eq!(
            pcp(&[
                ("pbp_b7a_copay_yn", "1"),
                ("pbp_b7a_copay_amt_mc_min", "0.00"),
                ("pbp_b7a_copay_amt_mc_max", "0.00"),
                ("pbp_b7a_coins_yn", "2")
            ]),
            money(0)
        );
        assert_eq!(
            pcp(&[
                ("pbp_b7a_copay_yn", "2"),
                ("pbp_b7a_coins_yn", "1"),
                ("pbp_b7a_coins_pct_mc_min", "20"),
                ("pbp_b7a_coins_pct_mc_max", "20")
            ]),
            Value::between(Kind::Percent, Kind::PercentRange, 2000, 2000)
        );
        assert_eq!(
            pcp(&[("pbp_b7a_copay_yn", "2"), ("pbp_b7a_coins_yn", "2")]),
            money(0).note("no_cost_share"),
            "a $0 inferred from two answers says so"
        );
        assert!(pcp(&[]).is_unknown());
        let specialist = read(
            "copay_specialist",
            &[
                ("pbp_b7d_copay_yn", "3"),
                ("pbp_b7d_copay_amt_mc_min", "10.00"),
                ("pbp_b7d_copay_amt_mc_max", "45.00"),
                ("pbp_b7d_coins_yn", "2"),
            ],
        );
        assert_eq!(
            (specialist.kind, specialist.low, specialist.high),
            (Kind::AmountRange, Some(1000), Some(4500))
        );
        let er = read(
            "copay_emergency",
            &[("pbp_b4a_copay_yn", "1"), ("pbp_b4a_copay_amt_mc_min", "130.00"), ("pbp_b4a_coins_yn", "1")],
        );
        assert_eq!(er, money(13_000).note("and_coinsurance"));
        let backwards = read(
            "copay_urgent",
            &[
                ("pbp_b4b_copay_yn", "1"),
                ("pbp_b4b_copay_amt_mc_min", "50.00"),
                ("pbp_b4b_copay_amt_mc_max", "40.00"),
            ],
        );
        assert!(backwards.is_unknown());
    }

    #[test]
    fn deductibles_and_limits_follow_each_plan_type() {
        let d = |pairs: &[(&str, &str)]| read("deductible", pairs);
        assert_eq!(d(&[("pbp_d_inn_deduct_yn", "1"), ("pbp_d_inn_deduct_amt", "250.00")]), money(25_000));
        assert_eq!(
            d(&[
                ("pbp_d_inn_deduct_yn", "2"),
                ("pbp_d_comb_deduct_yn", "1"),
                ("pbp_d_comb_deduct_amt", "500.00")
            ]),
            money(50_000)
        );
        assert_eq!(d(&[("pbp_d_inn_deduct_yn", "2")]), money(0).note("no_deductible"));
        assert_eq!(
            d(&[("pbp_d_inn_deduct_yn", "1"), ("pbp_d_inn_deduct_partb_yn", "1")]),
            Value::unknown("medicare_defined")
        );
        assert_eq!(
            d(&[
                ("pbp_d_ann_deduct_yn", "1"),
                ("pbp_d_ann_deduct_amt_type", "4"),
                ("pbp_d_ann_deduct_amt", "1000.00")
            ]),
            money(100_000)
        );
        assert_eq!(
            d(&[("pbp_d_ann_deduct_yn", "1"), ("pbp_d_ann_deduct_amt_type", "2")]),
            Value::unknown("medicare_defined")
        );
        assert_eq!(d(&[("pbp_d_ann_deduct_yn", "2")]), money(0).note("no_deductible"));
        assert_eq!(
            read(
                "moop_combined",
                &[("pbp_d_comb_max_enr_amt_yn", "1"), ("pbp_d_comb_max_enr_amt", "14800.00")]
            ),
            money(1_480_000)
        );
        assert_eq!(read("moop_out", &[("pbp_d_oon_max_enr_oopc_yn", "2")]), Value::none().note("no_limit"));
        assert!(read("moop_out", &[]).is_unknown());
        let giveback = read(
            "part_b_reduction",
            &[("pbp_d_mco_pay_reduct_yn", "1"), ("pbp_d_mco_pay_reduct_amt", "70.00")],
        );
        assert_eq!((giveback.low, giveback.per), (Some(7000), Some("month")));
    }

    #[test]
    fn the_first_hospital_interval_is_per_day_or_per_stay() {
        let per_day = read(
            "hospital_stay",
            &[
                ("pbp_b1a_copay_yn", "1"),
                ("pbp_b1a_coins_yn", "2"),
                ("pbp_b1a_mc_copay_cstshr_yn_t1", "2"),
                ("pbp_b1a_copay_mcs_int_num_t1", "3"),
                ("pbp_b1a_copay_mcs_amt_t1", "0.00"),
                ("pbp_b1a_copay_mcs_amt_int1_t1", "395.00"),
                ("pbp_b1a_copay_mcs_bgnd_int1_t1", "1"),
                ("pbp_b1a_copay_mcs_endd_int1_t1", "5"),
            ],
        );
        assert_eq!(
            (per_day.low, per_day.per, per_day.days.as_deref()),
            (Some(39_500), Some("day"), Some("1-5"))
        );
        let per_stay = read(
            "hospital_stay",
            &[
                ("pbp_b1a_copay_yn", "1"),
                ("pbp_b1a_copay_mcs_int_num_t1", "1"),
                ("pbp_b1a_copay_mcs_amt_t1", "2240.00"),
                ("pbp_b1a_cost_vary_tiers_yn", "1"),
            ],
        );
        assert_eq!(per_stay, money(224_000).per(Some("stay")).note("varies_by_hospital"));
        let defined =
            read("hospital_stay", &[("pbp_b1a_coins_yn", "1"), ("pbp_b1a_mc_coins_cstshr_yn_t1", "1")]);
        assert_eq!(defined, Value::unknown("medicare_defined"));
    }

    #[test]
    fn drug_figures_prefer_the_preferred_retail_pharmacy() {
        let preferred =
            read("tier_1", &[("mrx_tier_rspfd_copay_1m", "0.00"), ("mrx_tier_rstd_copay_1m", "5.00")]);
        assert_eq!(preferred, money(0));
        let standard = read("tier_3", &[("mrx_tier_rstd_copay_1m", "47.00")]);
        assert_eq!(standard, money(4700).note("standard_retail"));
        let coins = read("tier_4", &[("mrx_tier_rspfd_coins_1m", "25")]);
        assert_eq!((coins.kind, coins.low), (Kind::Percent, Some(2500)));
        assert!(read("tier_5", &[]).is_unknown());
        assert_eq!(figure("tier_2").only, Some((TIER, "2")));
        let ded = |pairs: &[(&str, &str)]| read("drug_deductible", pairs);
        assert_eq!(
            ded(&[
                ("mrx_drug_ben_yn", "1"),
                ("mrx_benefit_type", "4"),
                ("mrx_alt_ded_charge", "2"),
                ("mrx_alt_ded_amount", "615.00")
            ]),
            money(61_500)
        );
        assert_eq!(
            ded(&[("mrx_drug_ben_yn", "1"), ("mrx_benefit_type", "4"), ("mrx_alt_ded_charge", "3")]),
            money(0).note("no_deductible")
        );
        assert_eq!(
            ded(&[("mrx_drug_ben_yn", "1"), ("mrx_benefit_type", "1")]),
            Value::unknown("medicare_defined")
        );
        assert_eq!(ded(&[("mrx_drug_ben_yn", "2")]), Value::not_covered());
    }

    #[test]
    fn extras_say_covered_not_covered_or_how_much() {
        let dental = read(
            "dental_max",
            &[
                ("pbp_b16b_maxplan_pv_yn", "1"),
                ("pbp_b16b_maxplan_pv_amt", "2000.00"),
                ("pbp_b16b_maxplan_pv_per", "3"),
            ],
        );
        assert_eq!(dental, money(200_000).per(Some("year")));
        let split = read(
            "dental_max",
            &[
                ("pbp_b16b_maxplan_pv_yn", "2"),
                ("pbp_b16c_maxplan_cmp_yn", "1"),
                ("pbp_b16c_maxplan_cmp_type", "2"),
                ("pbp_b16c_maxplan_cmp_amt", "1500.00"),
                ("pbp_b16c_maxplan_cmp_per", "3"),
            ],
        );
        assert_eq!(split.note, Some("comprehensive"));
        assert_eq!(read("dental_max", &[("pbp_b16b_maxplan_pv_yn", "2")]), Value::none().note("no_limit"));
        assert!(read("dental_max", &[("pbp_b16c_maxplan_cmp_yn", "1")]).is_unknown());
        let eyewear = read(
            "eyewear",
            &[
                ("pbp_b17b_bendesc_yn", "1"),
                ("pbp_b17b_comb_maxplan_yn", "1"),
                ("pbp_b17b_comb_maxplan_amt", "200.00"),
                ("pbp_b17b_comb_maxplan_per", "2"),
            ],
        );
        assert_eq!(eyewear, money(20_000).per(Some("2_years")));
        assert_eq!(read("eyewear", &[("pbp_b17b_bendesc_yn", "2")]), Value::not_covered());
        let hearing = read(
            "hearing_aids",
            &[
                ("pbp_b18b_bendesc_yn", "1"),
                ("pbp_b18b_maxplan_yn", "1"),
                ("pbp_b18b_maxplan_amt", "1000.00"),
                ("pbp_b18b_maxplan_per", "3"),
                ("pbp_b18b_maxplan_perear", "1"),
            ],
        );
        assert_eq!(hearing, money(100_000).per(Some("year")).note("per_ear"));
        assert_eq!(
            read("hearing_aids", &[("pbp_b18b_bendesc_yn", "1"), ("pbp_b18b_maxplan_yn", "2")]),
            Value::yes()
        );
        let otc = read(
            "otc",
            &[
                ("pbp_b13b_bendesc_otc", "1"),
                ("pbp_b13b_maxplan_yn", "1"),
                ("pbp_b13b_maxplan_amt", "50.00"),
                ("pbp_b13b_otc_maxplan_per", "5"),
            ],
        );
        assert_eq!(otc, money(5000).per(Some("3_months")));
        assert_eq!(read("otc", &[("pbp_b13b_bendesc_otc", "2")]), Value::not_covered());
        assert_eq!(
            read("fitness", &[("pbp_b14c_bendesc_yn", "1"), ("pbp_b14c_bendesc_ehc", "14c1;14c4;")]),
            Value::yes()
        );
        assert_eq!(
            read("fitness", &[("pbp_b14c_bendesc_yn", "1"), ("pbp_b14c_bendesc_ehc", "14c14;")]),
            Value::no()
        );
    }

    #[test]
    fn a_plan_with_no_out_of_network_benefit_has_no_out_of_network_maximum() {
        let blank = [("pbp_a_plan_type", "01")];
        assert_eq!(read("moop_combined", &blank), Value::none().note("no_out_of_network"));
        assert_eq!(read("moop_out", &blank), Value::none().note("no_out_of_network"));
        assert_eq!(read("moop_out", &[("pbp_a_plan_type", "18")]), Value::none().note("no_out_of_network"));
        assert!(read("moop_out", &[("pbp_a_plan_type", "04")]).is_unknown(), "a PPO must answer");
        let no = [("pbp_a_plan_type", "04"), ("pbp_d_oon_max_enr_oopc_yn", "2")];
        assert_eq!(read("moop_out", &no), Value::none().note("no_limit"));
        let pffs =
            [("pbp_a_plan_type", "09"), ("pbp_d_maxenr_oopc_yn", "1"), ("pbp_d_maxenr_oopc_amt", "6700.00")];
        assert_eq!(read("moop_combined", &pffs), money(670_000));
    }

    #[test]
    fn an_otc_allowance_shared_with_other_benefits_comes_from_its_group() {
        let own = [("pbp_b13b_bendesc_otc", "1"), ("pbp_b13b_maxplan_yn", "2")];
        let grouped = [
            own[0],
            own[1],
            ("pbp_d_combo_nmc_cats_1", "14c4;"),
            ("pbp_d_combo_max_plan_ben_yn_1", "1"),
            ("pbp_d_combo_max_plan_ben_amt_1", "99.00"),
            ("pbp_d_combo_nmc_cats_2", "13b;18c;"),
            ("pbp_d_combo_max_plan_ben_yn_2", "1"),
            ("pbp_d_combo_max_plan_ben_amt_2", "50.00"),
            ("pbp_d_combo_max_plan_period_2", "7"),
        ];
        let shared = read("otc", &grouped);
        assert_eq!(
            (shared.low, shared.per, shared.note),
            (Some(5000), Some("month"), Some("shared_with_other_benefits"))
        );
        assert_eq!(read("otc", &own), Value::yes().note("no_limit"));
    }

    #[test]
    fn plans_without_routine_dental_and_actuarially_equivalent_drug_plans() {
        assert_eq!(read("dental_max", &[]), Value::not_covered());
        assert_eq!(read("dental_max", &[("pbp_b16c_maxplan_cmp_yn", "2")]), Value::none().note("no_limit"));
        let equivalent = [("mrx_drug_ben_yn", "1"), ("mrx_benefit_type", "2")];
        assert_eq!(read("drug_deductible", &equivalent), Value::unknown("medicare_defined"));
    }

    #[test]
    fn a_hospital_interval_without_its_days_is_unknown() {
        let stay = [
            ("pbp_b1a_copay_yn", "1"),
            ("pbp_b1a_copay_mcs_int_num_t1", "2"),
            ("pbp_b1a_copay_mcs_amt_int1_t1", "395.00"),
        ];
        assert_eq!(read("hospital_stay", &stay), Value::unknown("not_answered"));
        let with_days = [
            stay[0],
            stay[1],
            stay[2],
            ("pbp_b1a_copay_mcs_bgnd_int1_t1", "1"),
            ("pbp_b1a_copay_mcs_endd_int1_t1", "5"),
        ];
        let value = read("hospital_stay", &with_days);
        assert_eq!((value.low, value.days.as_deref()), (Some(39_500), Some("1-5")));
    }
}
