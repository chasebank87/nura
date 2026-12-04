//! Which lines are one person, and which policies are here already.

use std::collections::HashMap;

use rusqlite::Connection;

use super::{
    fields,
    layout::plain,
    records::{Difference, Existing, Near, Record},
    secret, sheet,
};
use crate::{
    error::Result,
    records::{Row, allowance, rows},
};

/// The user took this line out of its person.
pub const ALONE: &str = "alone";

/// Who a line says that it is. Only what was read counts, so a correction never tears lines apart.
struct Who {
    name: String,
    birth: Option<String>,
    number: String,
}

fn who(record: &Record) -> Who {
    let reads = fields::read(&record.mapping, &record.cells, &fields::Edits::new(), &Default::default());
    let find = |f: &str| reads.iter().find(|r| r.field == f);
    let name = find("name").map(|r| r.value.clone().unwrap_or_else(|| r.read.clone())).unwrap_or_default();
    let printed =
        |r: &&fields::Read| !r.read.is_empty() && !sheet::signs(&r.read) && !sheet::placeholder(&r.read);
    // A layout matched before there was a member ID has it as the policy number.
    let number = find("member_id")
        .filter(printed)
        .or_else(|| record.policy.iter().find(|r| r.field == "policy_number").filter(printed));
    Who {
        name: sorted(&name),
        birth: find("birth_date").and_then(|r| r.value.clone()),
        number: number.map(|r| plain(&r.read)).unwrap_or_default(),
    }
}

struct Union(Vec<usize>);

impl Union {
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        // The first line leads.
        self.0[a.max(b)] = a.min(b);
    }
}

/// Fills in what the records say together: people, policies, and what is here already.
pub fn assemble(db: &Connection, records: &mut [Record]) -> Result<()> {
    policies(db, records)?;
    let whos: Vec<Who> = records.iter().map(who).collect();
    let mut union = Union((0..records.len()).collect());
    let grouped = |r: &Record| r.has_policy() && r.person.as_deref() != Some(ALONE);
    let mut offers: Vec<(usize, usize)> = vec![];
    let mut apart: Vec<(usize, usize)> = vec![];
    let mut by_number: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, record) in records.iter().enumerate().filter(|(_, r)| grouped(r)) {
        if !whos[i].number.is_empty() {
            by_number.entry(&whos[i].number).or_default().push(i);
        }
        if !whos[i].name.is_empty() {
            by_name.entry(&whos[i].name).or_default().push(i);
        }
        if let Some(with) = record.person.as_deref().and_then(|p| p.strip_prefix('='))
            && let Some(other) = records.iter().position(|r| r.id == with)
            && records[other].finished() == record.finished()
        {
            union.join(i, other);
        }
    }
    let pairs = |all: &HashMap<&str, Vec<usize>>| -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = all
            .values()
            .flat_map(|same| {
                // A value that hundreds of lines share says nothing about a person.
                let same = if same.len() > 60 { &same[..0] } else { &same[..] };
                same.iter()
                    .enumerate()
                    .flat_map(move |(n, a)| same[n + 1..].iter().map(move |b| (*a, *b)))
                    .collect::<Vec<_>>()
            })
            .collect();
        out.sort_unstable();
        out
    };
    // Who was added already is a customer now, and is offered as one.
    let fresh = |a: usize, b: usize| records[a].finished() == records[b].finished();
    for (a, b) in pairs(&by_number) {
        if !fresh(a, b) {
            continue;
        }
        let (x, y) = (&whos[a], &whos[b]);
        let names = x.name == y.name && !x.name.is_empty();
        match (&x.birth, &y.birth) {
            (Some(p), Some(q)) if names && p == q => union.join(a, b),
            (Some(p), Some(q)) if p != q => apart.push((a, b)),
            _ if !names => apart.push((a, b)),
            _ => offers.push((a, b)),
        }
    }
    for (a, b) in pairs(&by_name) {
        if !fresh(a, b) {
            continue;
        }
        let (x, y) = (&whos[a], &whos[b]);
        let born = matches!((&x.birth, &y.birth), (Some(p), Some(q)) if p != q);
        if !born && (x.number != y.number || x.number.is_empty()) {
            offers.push((a, b));
        }
    }
    let leads: Vec<usize> = (0..records.len()).map(|i| union.root(i)).collect();
    for i in 0..records.len() {
        let lead = records[leads[i]].id.clone();
        records[i].lead = lead;
    }
    let mut groups: Vec<Vec<usize>> = vec![vec![]; records.len()];
    for (i, lead) in leads.iter().enumerate() {
        groups[*lead].push(i);
    }
    for (lead, lines) in groups.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
        // What was said while the lines were apart still counts.
        let mut edits = fields::Edits::new();
        let mut checked = records[lead].checked.clone();
        for line in lines {
            for (field, value) in &records[*line].edits {
                edits.entry(field.clone()).or_insert_with(|| value.clone());
            }
            checked.extend(records[*line].checked.iter().filter(|c| c.contains(':')).cloned());
        }
        let reads = if lines.len() == 1 && !records[lead].has_policy() {
            let r = &records[lead];
            fields::read(&r.mapping, &r.cells, &r.edits, &r.checked)
        } else {
            let parts: Vec<(&[Option<String>], &[_])> =
                lines.iter().map(|i| (&records[*i].mapping[..], &records[*i].cells[..])).collect();
            fields::together(&parts, &edits, &checked)
        };
        records[lead].reads = reads;
        records[lead].checked = checked;
        records[lead].lines = lines.iter().map(|i| records[*i].id.clone()).collect();
    }
    let names: Vec<String> = records.iter().map(Record::name).collect();
    for (pairs, word) in [(offers, "offer"), (apart, "apart")] {
        for (a, b) in pairs {
            let (a, b) = (leads[a], leads[b]);
            if a == b || records[a].finished() || records[b].finished() {
                continue;
            }
            let said = |one: usize, other: usize| {
                records[one].checked.iter().any(|c| {
                    c.strip_prefix("offer:").or(c.strip_prefix("apart:")) == Some(records[other].id.as_str())
                })
            };
            if said(a, b) || said(b, a) {
                continue;
            }
            for (one, other) in [(a, b), (b, a)] {
                let near = Near { id: records[other].id.clone(), name: names[other].clone() };
                let list = if word == "offer" { &mut records[one].offers } else { &mut records[one].apart };
                if !list.contains(&near) {
                    list.push(near);
                }
            }
        }
    }
    // One question about two people is enough.
    for record in records.iter_mut() {
        let apart = record.apart.clone();
        record.offers.retain(|o| !apart.contains(o));
    }
    for (lead, lines) in groups.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
        let mut owners: Vec<Near> = vec![];
        for existing in lines.iter().filter_map(|i| records[*i].existing.as_ref()) {
            let near = Near { id: existing.customer_id.clone(), name: existing.customer.clone() };
            if !owners.contains(&near) {
                owners.push(near);
            }
        }
        let open = lines.iter().map(|i| records[*i].open_line()).sum::<usize>();
        records[lead].open = records[lead].open_person() + open;
        records[lead].policies = lines.iter().filter(|i| records[**i].wants_policy()).count();
        records[lead].owners = owners;
    }
    Ok(())
}

/// Reads the policies of the lines and finds those that are here already.
fn policies(db: &Connection, records: &mut [Record]) -> Result<()> {
    let mut shapes: HashMap<String, (usize, usize)> = HashMap::new();
    for record in records.iter() {
        let at = record.mapping.iter().position(|m| m.as_deref() == Some("policy_number"));
        if let Some(cell) = at.and_then(|at| record.cells.get(at)).filter(|c| !c.text.is_empty()) {
            let count = shapes.entry(record.signature.clone()).or_default();
            count.0 += 1;
            count.1 += usize::from(secret::member_id(&cell.text));
        }
    }
    let mut any = false;
    for record in records.iter_mut().filter(|r| fields::has_policy(&r.mapping)) {
        any = true;
        let (all, numbered) = shapes.get(&record.signature).copied().unwrap_or_default();
        let numbered = all >= 5 && numbered * 10 >= all * 7;
        record.policy = fields::policy(
            &record.mapping,
            &record.cells,
            &record.edits,
            &record.checked,
            &record.extra,
            numbered,
        );
    }
    if !any {
        return Ok(());
    }
    let mut here: HashMap<String, Vec<(String, Row)>> = HashMap::new();
    for row in rows(
        db,
        "SELECT p.id, p.version, p.customer_id, c.name AS customer, c.member_id, p.carrier, p.plan_name, p.policy_number, p.sale_date,
            p.effective_date, p.end_date, p.status FROM policy p JOIN customer c ON c.id = p.customer_id
         WHERE p.deleted_at IS NULL",
        [],
    )? {
        let text = |f: &str| row[f].as_str().unwrap_or_default().to_owned();
        // A policy without a number is known by its customer's member ID, or else by the name.
        let number = [text("policy_number"), text("member_id")]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or_else(|| sorted(&text("customer")));
        let at = key(&text("carrier"), &number, "", &text("effective_date"));
        here.entry(at).or_default().push((plain(&text("plan_name")), row));
    }
    let mut first: HashMap<String, String> = HashMap::new();
    for record in records.iter_mut().filter(|r| r.has_policy() && !r.finished() && r.state != "skipped") {
        let of = |f: &str| record.get(f).unwrap_or_default();
        let who = who(record);
        let number =
            [of("policy_number"), who.number].into_iter().find(|n| !n.is_empty()).unwrap_or(who.name);
        if number.is_empty() {
            continue;
        }
        let key = key(&record.extra.carrier, &number, &of("product"), &of("effective_date"));
        let product = plain(&of("product"));
        let all = here.get(&self::key(&record.extra.carrier, &number, "", &of("effective_date")));
        let same = all.and_then(|all| all.iter().find(|(p, _)| *p == product));
        // A product that was cut off on paper is the same as the whole one, when only one is like it.
        let like = |(p, _): &&(String, Row)| {
            product.len() >= 3 && (p.starts_with(&product) || product.starts_with(p.as_str()))
        };
        let mut near = all.into_iter().flatten().filter(like);
        let near = near.next().filter(|_| near.next().is_none());
        if let Some((_, row)) = same.or(near) {
            record.existing = Some(existing(db, row, record)?);
        }
        match first.get(&key) {
            Some(id) => record.repeat = Some(id.clone()),
            None => drop(first.insert(key, record.id.clone())),
        }
    }
    Ok(())
}

fn sorted(name: &str) -> String {
    let mut words: Vec<String> = name.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect();
    words.sort();
    words.join(" ")
}

fn key(carrier: &str, number: &str, product: &str, effective: &str) -> String {
    format!("{}|{}|{}|{effective}", plain(carrier), plain(number), plain(product))
}

/// What the line says differently. An empty value never replaces one.
fn existing(db: &Connection, row: &Row, record: &Record) -> Result<Existing> {
    let text = |f: &str| row[f].as_str().map(str::to_owned);
    let id = text("id").unwrap_or_default();
    let mut differences = vec![];
    let mut add = |field, now: Option<String>, new: Option<String>| {
        if let Some(new) = new.filter(|n| now.as_ref() != Some(n)) {
            differences.push(Difference { field, now, new });
        }
    };
    add("sale_date", text("sale_date"), record.get("sale_date"));
    add("end_date", text("end_date"), record.get("end_date"));
    let status = record.get("policy_status").filter(|s| {
        let moves = crate::records::policies::moves(row["status"].as_str().unwrap_or_default());
        moves.contains(&s.as_str()) && s != "cancelled"
    });
    add("status", text("status"), status);
    add("allowance", allowance::get(db, &id)?.0, record.get("allowance"));
    Ok(Existing {
        id,
        version: row["version"].as_i64().unwrap_or(0),
        customer_id: text("customer_id").unwrap_or_default(),
        customer: text("customer").unwrap_or_default(),
        plan_name: text("plan_name").unwrap_or_default(),
        differences,
    })
}
