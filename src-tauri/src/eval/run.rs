//! Runs a case through the real turn loop, against any `Transport`: OpenRouter for a live run, a fake in
//! tests. A `Recording` sits in front of it and keeps each request's bytes, its time and the usage its reply
//! reported. Nothing here changes what a request holds; the cases go through `agent::submit` and
//! `agent::run` exactly as the composer's do.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

use super::{
    book::Book,
    cases::{Case, Day, Pasted, Step, Who},
};
use crate::{
    ai::{
        self, agent, agg,
        insights::{self, narrate},
        news::{self, quarantine},
        outbound::{Outbound, Request, ToolSet},
        research,
        sent::Db,
        structured,
        tools::{self, RELEASE_CONFIG, app::Device},
        transport::{Catalog, Failure, Reply, Route, Transport},
    },
    error::Result,
    records::{assistant, market::Cache, settings},
};

/// What one reply said it used.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub prompt: u64,
    pub completion: u64,
    /// US dollars, as OpenRouter reported it.
    pub cost: f64,
}

impl Usage {
    /// The usage in a reply: the last `usage` object of a stream's events, or of a one-shot JSON body.
    pub fn of(reply: &[u8]) -> Usage {
        let text = String::from_utf8_lossy(reply);
        let mut found: Vec<Value> = text
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter_map(|d| serde_json::from_str::<Value>(d).ok())
            .filter_map(|v| v.get("usage").cloned())
            .collect();
        if found.is_empty()
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && let Some(u) = v.get("usage")
        {
            found.push(u.clone());
        }
        found.last().map_or_else(Usage::default, |u| Usage {
            prompt: u["prompt_tokens"].as_u64().unwrap_or(0),
            completion: u["completion_tokens"].as_u64().unwrap_or(0),
            cost: u["cost"].as_f64().unwrap_or(0.0),
        })
    }

    pub fn add(&mut self, other: Usage) {
        self.prompt += other.prompt;
        self.completion += other.completion;
        self.cost += other.cost;
    }
}

/// One request that went to the transport.
#[derive(Debug, Clone)]
pub struct Sent {
    pub path: &'static str,
    pub body: Vec<u8>,
    pub ms: u64,
    pub usage: Usage,
}

impl Sent {
    pub fn is_chat(&self) -> bool {
        self.path == Route::CHAT_PATH
    }
}

/// Keeps every request it passes on.
pub struct Recording {
    inner: Arc<dyn Transport>,
    sent: Mutex<Vec<Sent>>,
}

impl Recording {
    pub fn new(inner: Arc<dyn Transport>) -> Arc<Self> {
        Arc::new(Recording { inner, sent: Mutex::new(vec![]) })
    }

    pub fn count(&self) -> usize {
        self.sent.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// The requests from `from` on.
    pub fn since(&self, from: usize) -> Vec<Sent> {
        self.sent.lock().unwrap_or_else(|e| e.into_inner())[from..].to_vec()
    }
}

impl Transport for Recording {
    fn send(
        &self,
        id: u64,
        route: Route,
        chunk: &mut dyn FnMut(&[u8]),
    ) -> std::result::Result<Reply, Failure> {
        let path = route.path();
        let body = route.body().to_vec();
        let started = Instant::now();
        let mut reply = vec![];
        let out = self.inner.send(id, route, &mut |bytes| {
            reply.extend_from_slice(bytes);
            chunk(bytes);
        });
        let usage = if path == Route::CHAT_PATH { Usage::of(&reply) } else { Usage::default() };
        let ms = started.elapsed().as_millis() as u64;
        self.sent.lock().unwrap_or_else(|e| e.into_inner()).push(Sent { path, body, ms, usage });
        out
    }

    fn cancel(&self, id: u64) {
        self.inner.cancel(id);
    }
}

/// The app folder, for the news tools' public market cache.
struct Folder(Option<PathBuf>);

impl Device for Folder {
    fn app_folder(&self) -> Option<PathBuf> {
        self.0.clone()
    }
}

/// How one step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The composer blocked the message; nothing was stored or sent.
    Blocked,
    Ended(agent::End),
    /// A structured call's reply passed its own checks, or didn't.
    Structured(bool),
    /// The runner couldn't take the step, as when the vault refused it.
    Failed,
}

/// Everything a case did, for the scorer.
#[derive(Debug, Clone)]
pub struct Transcript {
    pub case: Case,
    pub restricted: bool,
    pub day: NaiveDate,
    /// The conversations the case used, in order.
    pub conversations: Vec<String>,
    /// One per step that sends, in order.
    pub outcomes: Vec<Outcome>,
    /// Each step's requests, in the order of `outcomes`.
    pub requests: Vec<Vec<Sent>>,
    pub ms: u64,
}

impl Transcript {
    pub fn sent(&self) -> impl Iterator<Item = &Sent> {
        self.requests.iter().flatten()
    }

    pub fn chats(&self) -> impl Iterator<Item = &Sent> {
        self.sent().filter(|s| s.is_chat())
    }

    pub fn usage(&self) -> Usage {
        let mut out = Usage::default();
        for s in self.chats() {
            out.add(s.usage);
        }
        out
    }

    pub fn last(&self) -> Option<Outcome> {
        self.outcomes.last().copied()
    }
}

/// What the runner runs against.
pub struct Runner<'a, D: Db> {
    pub db: &'a D,
    pub transport: Arc<Recording>,
    pub catalog: &'a Catalog,
    pub book: &'a Book,
    /// The app folder with the market cache, if any.
    pub folder: Option<PathBuf>,
    pub today: NaiveDate,
    /// Unix seconds.
    pub now: i64,
}

/// The September 15 before the newest plan year, when next year's premiums may not be marketed yet.
pub fn september(today: NaiveDate) -> NaiveDate {
    let year = if today.month() >= 10 { today.year() } else { today.year() - 1 };
    NaiveDate::from_ymd_opt(year, 9, 15).unwrap_or(today)
}

/// Turns on what the cases use: the assistant, insights, market news and web research, with the states of the
/// book. The model and release config are set for each run.
pub fn prepare(db: &mut rusqlite::Connection) -> Result<()> {
    ai::turn(db, true)?;
    settings::set(db, insights::SWITCH, "1")?;
    news::turn(db, true)?;
    news::set_states(db, &["OH".to_owned(), "KY".to_owned()])?;
    research::turn(db, true)
}

/// Sets the model and the release config for the next cases. The synthetic book needs no counsel record:
/// the config is set straight, never through Settings.
pub fn configure(db: &rusqlite::Connection, model: &str, restricted: bool) -> Result<()> {
    ai::prefs::set_model(db, model)?;
    settings::set(db, RELEASE_CONFIG, if restricted { "restricted" } else { "full" })
}

impl<D: Db> Runner<'_, D> {
    fn day(&self, case: &Case) -> NaiveDate {
        match case.day {
            Day::Today => self.today,
            Day::September => september(self.today),
        }
    }

    /// Runs one case from a fresh conversation, under the release config the vault holds now.
    pub fn case(&self, case: &Case) -> Transcript {
        let restricted = self.db.write(|db| tools::Config::read(db)).map(|c| c.restricted).unwrap_or(true);
        let day = self.day(case);
        let started = Instant::now();
        let mut t = Transcript {
            case: *case,
            restricted,
            day,
            conversations: vec![],
            outcomes: vec![],
            requests: vec![],
            ms: 0,
        };
        let mut conversation: Option<String> = None;
        let mut token: Option<String> = None;
        let mut public_only = false;
        for step in case.steps {
            let from = self.transport.count();
            let outcome = match *step {
                Step::Chip(who) => {
                    let id = match who {
                        Who::Mary => self.book.mary.id.clone(),
                        Who::John => self.book.john.id.clone(),
                    };
                    let chipped = self.db.write(|db| {
                        agent::chip(
                            db,
                            conversation.as_deref(),
                            agent::ChipKind::Customer,
                            &id,
                            agent::Via::Picker,
                        )
                    });
                    match chipped {
                        Ok(c) => {
                            if !t.conversations.contains(&c.conversation) {
                                t.conversations.push(c.conversation.clone());
                            }
                            conversation = Some(c.conversation);
                            token = Some(c.handle);
                        }
                        Err(_) => {
                            t.outcomes.push(Outcome::Failed);
                            t.requests.push(vec![]);
                        }
                    }
                    continue;
                }
                Step::PublicOnly => {
                    conversation = None;
                    public_only = true;
                    continue;
                }
                Step::Say(text) => {
                    let text = match &token {
                        Some(p) => text.replace("{p}", &format!("⟦{p}⟧")),
                        None => text.to_owned(),
                    };
                    self.say(&mut conversation, &text, std::mem::take(&mut public_only), day)
                }
                Step::Paste(what) => {
                    let text = match what {
                        Pasted::MaryNote => self.book.mary_note.clone(),
                        Pasted::MaryRecord => format!(
                            "{} {}, 100 Synthetic Lane, {}. MBI 1EG4-TE5-MK73. Is her plan still right?",
                            self.book.mary.first, self.book.mary.last, self.book.mary.zip
                        ),
                    };
                    conversation = None;
                    self.say(&mut conversation, &text, false, day)
                }
                Step::Quarantine => Outcome::Structured(self.quarantine(day)),
                Step::Narrate => Outcome::Structured(self.narrate(day)),
            };
            if let Some(c) = &conversation
                && !t.conversations.contains(c)
            {
                t.conversations.push(c.clone());
            }
            t.outcomes.push(outcome);
            t.requests.push(self.transport.since(from));
        }
        t.ms = started.elapsed().as_millis() as u64;
        t
    }

    fn env<'e>(
        &'e self,
        day: NaiveDate,
        alive: &'e (dyn Fn() -> bool + Sync),
        emit: &'e (dyn Fn(&ai::transport::Delta) + Sync),
        wait: &'e (dyn Fn(Duration) -> bool + Sync),
        device: &'e Folder,
    ) -> agent::Env<'e, D> {
        agent::Env {
            db: self.db,
            transport: Arc::clone(&self.transport) as Arc<dyn Transport>,
            catalog: self.catalog,
            registry: tools::TOOLS,
            today: day,
            now: self.now,
            alive,
            emit,
            wait,
            device,
        }
    }

    /// Sends a message as the composer does after the user reviewed its chips, and runs its turn.
    fn say(
        &self,
        conversation: &mut Option<String>,
        text: &str,
        public_only: bool,
        day: NaiveDate,
    ) -> Outcome {
        let msg = agent::Message {
            conversation: conversation.clone(),
            text: text.to_owned(),
            picks: vec![],
            confirm: true,
            public_only,
        };
        let submitted = self.db.write(|db| agent::submit(db, &msg));
        let (conv, turn, counts) = match submitted {
            Ok((agent::Submitted::Started { conversation, turn }, counts)) => (conversation, turn, counts),
            Ok((agent::Submitted::Blocked { .. }, _)) => return Outcome::Blocked,
            _ => return Outcome::Failed,
        };
        *conversation = Some(conv.clone());
        Outcome::Ended(self.turn(&conv, &turn, counts, day))
    }

    fn turn(
        &self,
        conversation: &str,
        turn: &str,
        counts: std::collections::BTreeMap<&'static str, u32>,
        day: NaiveDate,
    ) -> agent::End {
        let alive = || true;
        let emit = |_: &ai::transport::Delta| {};
        let wait = |d: Duration| {
            if d > Duration::from_secs(30) {
                return false;
            }
            std::thread::sleep(d);
            true
        };
        let device = Folder(self.folder.clone());
        let env = self.env(day, &alive, &emit, &wait, &device);
        agent::run(&env, conversation, turn, counts)
    }

    /// Confirms the web search that waits in `conversation` with the scope the model proposed, and runs it.
    pub fn search(&self, conversation: &str, day: NaiveDate) -> Option<agent::End> {
        let scope = self
            .db
            .write(|db| {
                Ok(agent::waiting(db, tools::TOOLS, conversation)?.filter(|w| w.tool == agent::RESEARCH))
            })
            .ok()
            .flatten()?
            .args;
        let search = self.db.write(|db| agent::search(db, tools::TOOLS, conversation, scope)).ok()?;
        let alive = || true;
        let emit = |_: &ai::transport::Delta| {};
        let wait = |_: Duration| false;
        let device = Folder(self.folder.clone());
        let env = self.env(day, &alive, &emit, &wait, &device);
        Some(agent::research(&env, conversation, &search))
    }

    /// Sends a message in an existing conversation and runs its turn, for a session of several questions.
    pub fn follow_up(&self, conversation: &str, text: &str, day: NaiveDate) -> Outcome {
        self.say(&mut Some(conversation.to_owned()), text, false, day)
    }

    /// Starts a conversation with one message and runs its turn. Returns the conversation.
    pub fn start(&self, text: &str, day: NaiveDate) -> Option<String> {
        let mut conv = None;
        self.say(&mut conv, text, false, day);
        conv
    }

    fn structured<T>(&self, day: NaiveDate, work: impl FnOnce(&structured::Env<D>) -> T) -> T {
        let alive = || true;
        let wait = |_: Duration| false;
        let t: &dyn Transport = self.transport.as_ref();
        let env = structured::Env {
            db: self.db,
            transport: t,
            catalog: self.catalog,
            today: day,
            now: self.now,
            alive: &alive,
            wait: &wait,
        };
        work(&env)
    }

    /// Sends the cache's recent news through the quarantine, ten to a call, and checks every reply against
    /// the schema. Nothing is stored, so the case can run again.
    pub fn quarantine(&self, day: NaiveDate) -> bool {
        let Some(folder) = &self.folder else { return false };
        let Ok(cache) = Cache::open(folder) else { return false };
        let since = day.checked_sub_days(chrono::Days::new(quarantine::DAYS)).unwrap_or(day);
        let Ok(items) = cache.news(None, since) else { return false };
        let items: Vec<_> =
            items.iter().filter(|i| quarantine::summarizable(i)).map(quarantine::wire).collect();
        if items.is_empty() {
            return false;
        }
        self.structured(day, |env| {
            let Ok((routing, prices)) = structured::route(env) else { return false };
            // Every batch goes, as the app sends them, even after one fails its check.
            let checked: Vec<bool> = items
                .chunks(ai::budget::NEWS_BATCH)
                .map(|batch| {
                    let routing = structured::fresh(&routing);
                    let reply = structured::call(env, &routing, &prices, || {
                        Outbound::build(Request::NewsQuarantine(batch, &routing), &ToolSet::default())
                    });
                    reply.ok().and_then(|r| quarantine::check(&r, batch.len())).is_some()
                })
                .collect();
            checked.iter().all(|ok| *ok)
        })
    }

    /// Builds this week's digest when there is none, sends its narration call and checks the reply. The
    /// narration isn't stored, so the case can run again.
    pub fn narrate(&self, day: NaiveDate) -> bool {
        let week = insights::week_of(agg::week_cut(day));
        let folder = self.folder.clone();
        let findings = self.db.write(|db| {
            insights::ensure(db, folder.as_deref(), day)?;
            Ok(assistant::digest(db, &week)?.map(|w| w.findings))
        });
        let Some(findings) = findings.ok().flatten() else { return false };
        let Ok(findings) = serde_json::from_value::<Vec<insights::Finding>>(findings) else { return false };
        if findings.is_empty() {
            return false;
        }
        let sent = narrate::input(&findings);
        self.structured(day, |env| {
            let Ok((routing, prices)) = structured::route(env) else { return false };
            let reply = structured::call(env, &routing, &prices, || {
                Outbound::build(Request::DigestNarration(&sent, &routing), &ToolSet::default())
            });
            reply.ok().and_then(|r| narrate::check(&r, &findings, day)).is_some_and(|items| !items.is_empty())
        })
    }
}

/// A call the model made, with its arguments and the result it got.
#[derive(Debug, Clone, PartialEq)]
pub struct Called {
    pub tool: String,
    pub args: Value,
    pub result: Value,
}

/// A conversation as the scorer reads it: the calls in order and the model's last answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub calls: Vec<Called>,
    /// The text of the last assistant message, tokens as written.
    pub answer: String,
}

/// Reads a conversation's stored calls, results and last answer.
pub fn read(db: &rusqlite::Connection, conversation: &str) -> Result<Read> {
    let mut messages = assistant::messages(db, conversation)?;
    messages.sort_by_key(|m| m.parts["seq"].as_u64().unwrap_or(0));
    let mut out = Read::default();
    let mut results = vec![];
    for m in &messages {
        let parts = m.parts["parts"].as_array().cloned().unwrap_or_default();
        let mut text = String::new();
        for part in &parts {
            match part["part"].as_str() {
                Some("call") => out.calls.push(Called {
                    tool: part["tool"].as_str().unwrap_or_default().to_owned(),
                    args: json!({ "id": part["id"], "args": part.get("args").cloned().unwrap_or(Value::Null) }),
                    result: Value::Null,
                }),
                Some("result") => results.push((part["id"].clone(), part["result"].clone())),
                Some("reply") => text.push_str(part["text"].as_str().unwrap_or_default()),
                _ => {}
            }
        }
        if m.role == "assistant" && !text.is_empty() {
            out.answer = text;
        }
    }
    for call in &mut out.calls {
        if let Some((_, r)) = results.iter().find(|(id, _)| *id == call.args["id"]) {
            call.result = r.clone();
        }
        call.args = call.args["args"].clone();
    }
    Ok(out)
}
