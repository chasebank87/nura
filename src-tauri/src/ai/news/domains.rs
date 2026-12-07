//! Each state's insurance department domain (spec §8.3). A state the user adds under Settings › Market news
//! joins `web_research`'s allowed domains with its department's domain. Nura never requests these itself;
//! they only limit where a confirmed web search may cite from.
//!
//! The owner should check this table against each department's site before release: some departments sit
//! on a state's shared domain, and those entries allow that whole domain.

/// (USPS, domain) for each state and DC.
pub const DEPARTMENTS: &[(&str, &str)] = &[
    ("AL", "aldoi.gov"),
    ("AK", "commerce.alaska.gov"),
    ("AZ", "difi.az.gov"),
    ("AR", "insurance.arkansas.gov"),
    ("CA", "insurance.ca.gov"),
    ("CO", "doi.colorado.gov"),
    ("CT", "portal.ct.gov"),
    ("DE", "insurance.delaware.gov"),
    ("DC", "disb.dc.gov"),
    ("FL", "floir.com"),
    ("GA", "oci.georgia.gov"),
    ("HI", "cca.hawaii.gov"),
    ("ID", "doi.idaho.gov"),
    ("IL", "idoi.illinois.gov"),
    ("IN", "in.gov"),
    ("IA", "iid.iowa.gov"),
    ("KS", "insurance.kansas.gov"),
    ("KY", "insurance.ky.gov"),
    ("LA", "ldi.la.gov"),
    ("ME", "maine.gov"),
    ("MD", "insurance.maryland.gov"),
    ("MA", "mass.gov"),
    ("MI", "michigan.gov"),
    ("MN", "mn.gov"),
    ("MS", "mid.ms.gov"),
    ("MO", "insurance.mo.gov"),
    ("MT", "csimt.gov"),
    ("NE", "doi.nebraska.gov"),
    ("NV", "doi.nv.gov"),
    ("NH", "insurance.nh.gov"),
    ("NJ", "nj.gov"),
    ("NM", "osi.state.nm.us"),
    ("NY", "dfs.ny.gov"),
    ("NC", "ncdoi.gov"),
    ("ND", "insurance.nd.gov"),
    ("OH", "insurance.ohio.gov"),
    ("OK", "oid.ok.gov"),
    ("OR", "dfr.oregon.gov"),
    ("PA", "insurance.pa.gov"),
    ("RI", "dbr.ri.gov"),
    ("SC", "doi.sc.gov"),
    ("SD", "dlr.sd.gov"),
    ("TN", "tn.gov"),
    ("TX", "tdi.texas.gov"),
    ("UT", "insurance.utah.gov"),
    ("VT", "dfr.vermont.gov"),
    ("VA", "scc.virginia.gov"),
    ("WA", "insurance.wa.gov"),
    ("WV", "wvinsurance.gov"),
    ("WI", "oci.wi.gov"),
    ("WY", "doi.wyo.gov"),
];

/// A state's insurance department domain.
pub fn department(state: &str) -> Option<&'static str> {
    DEPARTMENTS.iter().find(|(s, _)| *s == state).map(|(_, d)| *d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::counties;

    #[test]
    fn every_state_has_one_department_domain() {
        for (_, abbr, _) in counties::states() {
            let domain = department(abbr).unwrap_or_else(|| panic!("{abbr}"));
            assert!(domain.contains('.') && domain == domain.to_ascii_lowercase(), "{domain}");
        }
        assert_eq!(DEPARTMENTS.len(), counties::states().count());
    }
}
