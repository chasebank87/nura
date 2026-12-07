# Compliance research for the Nura AI agent in a Medicare agent CRM

Snapshot date: 2026-12-05. eCFR title 42 is current to 2026-12-03 per the eCFR API. "UNVERIFIED" marks anything I did not read in a primary source this session.

## 0. Key conclusion for the privacy rule

The planned rule that "public info (name, phone, zip, address) may go to the LLM" does not hold up legally.

- **The court's own words.** In *Americans for Beneficiary Choice v. HHS*, No. 4:24-cv-00439-O (N.D. Tex., Aug. 18, 2025), ECF 71 at 4, the court describes the data covered by the CY2025 consent rule. That is a beneficiary's "name, address, and phone number" plus "any other information given by the beneficiary for the purpose of finding an appropriate MA or Part D plan." The court then says: "Notably, this same data qualifies as 'protected health information' for purposes of [HIPAA]. 45 C.F.R. § 164.105(c)." https://storage.courtlistener.com/recap/gov.uscourts.txnd.389872/gov.uscourts.txnd.389872.71.0.pdf
- **Context changes the status.** A name and address alone is public. Paired with "is a Medicare or MA customer of this agent," it is individually identifiable information about health-plan enrollment. When the agent holds it as a carrier's business associate, it is PHI.
- **OpenRouter.** It publishes no HIPAA BAA (UNVERIFIED; only a third-party source says so: https://anarlog.so/blog/openrouter-data-retention-policy). Its ZDR docs never mention HIPAA or a BAA: https://openrouter.ai/docs/guides/privacy/zero-data-retention
- **HHS cloud guidance.** A service that "creates, receives, maintains or transmits" ePHI is a business associate even if it cannot view the data. The narrow conduit exception does not apply to it. https://www.hhs.gov/hipaa/for-professionals/special-topics/health-information-technology/cloud-computing/index.html (not fetched this session; well-established).

**Spec requirement P0.** No direct identifier of any customer, prospect, caregiver or beneficiary goes to OpenRouter. That covers name, phone, email, street address, full ZIP, date of birth, MBI, SSN, policy number, carrier member ID, and free-text notes. "Public" fields are not exempt.

- **Pseudonyms.** Tools return opaque handles such as `C-7f3a`. The handles are resolved back to real values only locally in Rust, after the model responds, for display or drafting.
- **What may be sent.** Aggregates and fields de-identified to HIPAA Safe Harbor, 45 CFR 164.514(b)(2): no geography finer than state except the 3-digit ZIP prefix where that area has more than 20,000 people, no dates finer than year, and ages over 89 grouped together. https://www.ecfr.gov/current/title-42/... (§164.514 is in title 45: https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-E/section-164.514)
- **Small cells.** Suppress any aggregate cell under 11, following the CMS cell-size suppression policy: https://resdac.org/articles/cms-cell-size-suppression-policy
- **Model routing.** Every request sets `provider.zdr: true` (docs above) and OpenRouter input/output logging stays off. This only reduces retention risk. It does not replace a BAA.

## 1. CMS marketing rules (42 CFR 422/423 Subpart V)

Part 423.22xx mirrors 422.22xx for Part D. Sources:

- 422.2260: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2260
- 422.2262: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2262
- 422.2263: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2263
- 422.2264: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2264
- 422.2267: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2267
- 422.2274: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2274
- Part 423 equivalent example: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-423/subpart-V/section-423.2267

MCMG: the newest full MCMG on cms.gov appears to be the 3-16-2022 version. CMS has since moved most of that guidance into regulation. Index page: https://www.cms.gov/medicare/health-drug-plans/managed-care-marketing/medicare-guidelines; PDF: https://www.cms.gov/files/document/medicare-communications-marketing-guidelines-2-9-2022.pdf. UNVERIFIED that no newer MCMG exists.

### Definitions (422.2260)

- **Marketing** is a communication that meets both tests:
  - **Intent:** to draw attention to an MA plan, to influence plan selection, or to influence a member to stay enrolled.
  - **Content:** it covers a plan's benefits, benefit structure, premiums or cost sharing; its ranking or Star Ratings; or its rewards and incentives.
  - CMS judges intent from audience, timing and context, not from the stated intent.
- **Communications** are broader; marketing is a subset.
- **TPMO** means organizations and individuals, "including independent agents and brokers," who are paid to do lead generation, marketing, sales or enrollment in the chain of enrollment. The CRM user is a TPMO.

**Spec implication:** any beneficiary-facing text Nura drafts that names plan benefits, premiums, cost sharing, Star Ratings or comparisons is marketing.

### Banned content and required content (422.2262, 422.2263)

Nura must refuse or rewrite drafts that do any of the following:

- **Mislead or confuse.** Misrepresenting the plan is banned (422.2262 intro and (a)(1)(i)).
- **Target by income or health status.** Banned unless the plan is a D-SNP or SNP ((a)(1)(iii)–(iv), (xv)).
  - The aggregate insight "clients with diabetes → pitch a plan" is health-status targeting. It is allowed only for SNPs (C-SNP or D-SNP).
- **Imply plans are only for seniors** ((v)).
- **Claim CMS, Medicare or HHS endorsement or recommendation** ((ix)).
- **Use "free" for a $0 premium**, reduced cost sharing or LIS ((xi)).
- **Imply the plan is a Medicare supplement** ((xii)).
- **Use the Medicare name, CMS logo or Medicare card in a misleading way** ((xvii)). The card image needs CMS authorization.
- **Leave the plan type off a plan name** ((viii)), e.g. "X Medicare Advantage (HMO)". This is an MA-organization obligation that carries into agent copy.
- **Fake or improper testimonials.** Endorsers must have been enrolled when they gave the endorsement. Paid endorsements and actor portrayals must be labeled (422.2262(b)).
- **Phone numbers without required details.** Including 1-800-MEDICARE requires stating its hours, 24/7 (422.2262(c)(1)(iii)).
- **Prohibited inducements.** No cash rebates, no gifts above nominal value, no meals (422.2263(b)(1)–(3)). The nominal-value dollar figure is OIG/MCMG guidance (UNVERIFIED current figure).
- **Cross-selling.** No non-health products (annuities, life insurance) during an MA sales activity (422.2263(b)(4); 422.2264(c)(3)(iii)(C)).
- **Comparisons** must be "accurate, not misleading, and can be supported" (422.2263(b)(5)).
- **OEP restrictions (Jan 1–Mar 31).** No unsolicited OEP-themed outreach. No targeting people who made an AEP change. No contacting former enrollees who chose a new plan during AEP (422.2263(b)(7)).
- **Out-of-area benefits.** Do not advertise benefits not available where the ad runs ((b)(8)).
- **Missing organization name.** Marketing that names products, benefits or costs must name the MA organization or its HPMS marketing name, in 12-point type or larger and not as fine print ((b)(9)).
- **Savings claims** based on uninsured or unrealized costs are banned ((b)(10)).

**Star Ratings (422.2263(c)).** A draft that cites a rating must:

- cite the overall rating whenever it cites a single measure;
- say "out of 5 stars";
- state the Star Ratings contract year;
- stay within the service area the rating covers;
- not imply a higher overall rating from one sub-measure;
- show the Low Performing Icon and its meaning for LPI contracts, without minimizing it.

**Superlatives.** The CY2027 rule dropped the requirement to cite the source in the material itself; current 422.2262(a)(1) no longer has the superlatives item. CMS can still ask for supporting data, and the anti-misleading rule still applies.

### Beneficiary contact (422.2264)

**Unsolicited contact is banned** for:

- door-to-door visits, including leaving materials unless an appointment was pre-scheduled;
- approaching people in common areas;
- direct messages on social media;
- cold calls, robocalls, text messages and voicemails, including:
  - calls based on referrals;
  - calls to former or disenrolling members (except disenrollment surveys);
  - calls to people who attended a sales event, unless they gave express permission;
  - calls to confirm receipt of mailed information.

**Allowed without a prior request:** mail and print, and email if every email has an opt-out ((a)(1)).

**Not unsolicited:** contact the beneficiary consented to or started, such as returning a call or answering a business reply card ((a)(3)).

**Plan business ((b)).** Agents may call clients enrolled in other products they sell, such as auto or home insurance. Unsolicited calls about other lines of business as a way to generate Medicare leads are banned. Plan-business contacts require a written opt-out notice at least once a year.

**Events ((c)), as amended by CY2027:**

- **Educational events** must be advertised as educational. No plan-specific marketing and no applications. Business cards, business reply cards and Scope of Appointment (SOA) forms may be collected; the CY2027 rule restored SOA collection here.
- **Marketing events** may follow an educational event. Attendees must be told the change is coming and be able to leave. The old 12-hour separation is gone.
- **At marketing events,** sign-in or contact information cannot be required to attend. No health screenings or surveys used for cherry-picking. Raffle data may be used only for the raffle.

**Scope of Appointment ((c)(3), 422.2274(b)(3)):**

- The SOA must be agreed and recorded before a personal marketing appointment, and must be in writing for in-person appointments.
- It is valid for 12 months.
- Health products not in the SOA need a new SOA.
- **The 48-hour wait is repealed** for CY2027 marketing starting Oct 1, 2026 (91 FR 17384 preamble; CMS tip sheet below). The 2023 rule (88 FR 22120) had added it. It no longer applies.

**Required topics before enrollment (422.2274(c)(12)).** The agent must cover:

- PCPs and specialists in network
- pharmacy
- drug coverage and costs
- service costs
- premiums
- benefits
- specific health needs

Nura can produce a checklist from these. It must not fill in the answers from customer data sent to the LLM.

### TPMO disclaimer: current wording (422.2267(e)(41), verbatim from eCFR as of 2026-12-03)

If the TPMO does not sell for every MA organization in the service area:

> "We do not offer every plan available in your area. Currently we represent [insert number of organizations] organizations which offer [insert number of plans] products in your area. Please contact Medicare.gov or 1-800-MEDICARE to get information on all of your options."

If it sells for all of them:

> "Currently we represent [insert number of organizations] organizations which offer [insert number of plans] products in your area. You can always contact Medicare.gov or 1-800-MEDICARE for help with plan choices."

**When it is required.** Any TPMO selling for more than one MA organization must give it:

- (ii) verbally on sales calls "prior to the discussion of any benefits";
- (iii) electronically "when communicating with a beneficiary through email, online chat, or other electronic means." This covers all electronic communication, not just marketing.
- (iv) prominently on TPMO websites;
- (v) in all TPMO marketing materials, including print and TV.

**CY2027 changes (91 FR 17384, Apr. 6, 2026; effective Jun 1, 2026; marketing provisions apply from Oct 1, 2026):**

- The SHIP reference was removed. The older text read "…Medicare.gov, 1-800-MEDICARE, or your local State Health Insurance Program (SHIP)…".
- The timing changed from "within the first minute of the call" to "prior to the discussion of any benefits."
- Sources:
  - Federal Register: https://www.federalregister.gov/documents/2026/04/06/2026-06600/medicare-program-contract-year-2027-and-certain-contract-year-2026-policy-and-technical-changes-to
  - CMS tip sheet (Sept 2026): https://www.cms.gov/files/document/changes-medicare-advantage-organization-medicare-drug-plan-sponsors-marketing-guidelines.pdf
  - CMS fact sheet: https://www.cms.gov/newsroom/fact-sheets/contract-year-2027-medicare-advantage-part-d-final-rule

**Spec:**

- Nura adds the disclaimer to every beneficiary-facing email, text or chat draft.
- The organization and plan counts come from agent-configured values per county or service area, checked against local appointment and CMS plan data.
- Nura never makes up the counts. It blocks the draft if the counts are missing for the recipient's county.
- The 125-character segmenting in some renderings is only a display artifact.

### Agent and TPMO obligations (422.2274), as published in eCFR

- **Call recording.** All marketing and sales calls, including the audio of web-based calls, must be recorded and kept for 6 years. Years 1–3 must be audio; years 4–6 may be full transcripts ((g)(2)(ii)). CY2027 cut this from 10 years.
- **Lead generation.** The TPMO must disclose that the person's information will go to a licensed agent, and tell them when they are being transferred ((g)(3)).
- **Data sharing ((g)(4), effective Oct 1, 2024).** Personal beneficiary data a TPMO collects for marketing or enrollment may be shared with another TPMO only with **prior express written consent**. Consent must come through a clear and conspicuous disclosure that lists each receiving entity and allows yes or no per TPMO.
  - **Court status:** upheld. In ABC v. HHS (ECF 71, Aug. 18, 2025) the court denied the challenge to the "Consent Requirement" (422.2274(g), 423.2274(g)), holding that CMS may limit harmful data sharing under the Medicare statute even where HIPAA would allow it.
  - The CY2027 preamble names (g)(4) as a protection still in force.
  - I found no appeal (UNVERIFIED).
- **Agent marketing materials** go to CMS through HPMS, via the plan, before use ((c)(7)). Agent-developed communications that are not marketing do not need a SMID (422.2262(d)(3)(v)). **Spec:** AI-drafted plan-specific marketing materials such as flyers, ads and social posts get a label: "Marketing material: requires carrier review/filing before use."
- **Compensation:**
  - The CY2025 "Fixed Fee" (the $100 administrative-payment cap folded into fair market value) and the "Contract-Terms Restriction" ((c)(13)) were **vacated** by the Aug. 18, 2025 judgment. The vacatur covers amendments to 422.2274(a), (c), (d), (e) and 423.2274(a), (c), (d), (e).
  - eCFR still prints the vacated text. Treat it as not in effect.
  - CY2027 rates come from CMS memo: https://advocacy.naifa.org/hubfs/CMS%20memo.6.5.pdf (secondary host; UNVERIFIED figures).
  - The CY2027 rule includes an RFI on "modernizing marketing oversight and agent/broker regulations." No AI-specific agent rule was finalized.
  - Commentary: https://www.morganlewis.com/fr/blogs/healthlawscan/2026/02/medicare-advantage-agent-and-broker-agreements-2025-in-review
- **AI in the CY2027 rule.** It mentions AI only in a risk-adjustment RFI and in comments on a diabetic-eye-exam measure, based on my grep of the full text. There is no rule on AI use by agents or TPMOs.

## 2. CMS AI guidance for MA (Feb 6, 2024 FAQ, CMS-4201-F)

- MA organizations may use algorithms or AI to *assist* coverage decisions, but must decide on the individual's circumstances under 422.101(c).
- Tools may not apply coverage criteria beyond what CMS allows.
- The MA organization stays responsible.
- CMS warns about bias and points to Section 1557.
- Memo copy: https://www.aamc.org/media/74896/download?attachment (AAMC host; official cms.gov URL not found). Summary: https://www.aha.org/frequently-asked-questions-faqs/2024-02-07-cms-faqs-2024-medicare-advantage-rule

**Relevance:** low, because the rule binds MA organizations, not agents. **Spec:** Nura must not predict or claim coverage determinations, medical necessity, prior-authorization outcomes or claim results. It should send those questions to the plan's member services or to 1-800-MEDICARE.

## 3. HIPAA status of an independent agent

- **Not a covered entity.** Covered entities are health plans, clearinghouses and providers that bill electronically. https://www.hhs.gov/hipaa/for-professionals/covered-entities/index.html
- **Usually a business associate, or a downstream FDR, of each carrier.** The agent creates or receives PHI on the plan's behalf for enrollment and member service. Carrier agent agreements usually include BAA terms (UNVERIFIED for any specific carrier; check the user's contracts).
  - BA definition: 45 CFR 160.103, https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-160/subpart-A/section-160.103
  - HHS FAQ titled "Must insurance agents that are business associates of a health plan seek prior authorization…" assumes agents can be BAs: https://www.hhs.gov/hipaa/for-professionals/faq/290/must-insurance-agents-seek-prior-authorization-to-talk-to-a-customer/index.html (403 when fetched; full text UNVERIFIED)
  - HHS BA overview: https://www.hhs.gov/hipaa/for-professionals/privacy/guidance/business-associates/index.html
- **Gray zone.** Prospect data the agent collects before enrollment, outside any carrier relationship, may not be PHI under HIPAA. It is still "personal beneficiary data" under 422.2274(g)(4) and under state insurance privacy law. Nura should treat all records the same way (legal judgment; UNVERIFIED).
- **Consequences:**
  - Sending PHI to an LLM vendor requires a subcontractor BAA (45 CFR 164.502(e), 164.504(e), 164.308(b)).
  - Without one, any PHI in a prompt is an impermissible disclosure and possibly a reportable breach (45 CFR 164.402).
  - OpenRouter's DPA says its ZDR list does "not constitute OpenRouter's guarantee of AI Model Provider compliance": https://openrouter.ai/assets/data-processing-agreement.pdf
  - OpenRouter has also removed endpoints from ZDR after incidents: https://openrouter.ai/blog/announcements/data-processing-incidents-on-inference-providers/
- **Not a fix for Nura's design:** a direct BAA with an underlying model provider. The user requires that no customer data leave the device at all, so this stays out of scope.

## 4. Other state and federal law (brief)

- **GLBA and state insurance privacy.** Producers are state insurance-department "licensees" under the NAIC Model Regulation 672 framework. Nonpublic personal financial information, including the fact that someone is a customer, can go to service providers only under contract exceptions. The health-information article defers to HIPAA where HIPAA applies.
  - https://content.naic.org/sites/default/files/model-law-672.pdf
  - State adoption chart: https://content.naic.org/sites/default/files/model-law-chart-mc-30-insurance-privacy-protection-in-response-to-gramm-leach-bliley-act.pdf
  - Producer coverage in each state: UNVERIFIED.
- **NAIC Insurance Data Security Model Law #668** (adopted in many states) requires licensees, including producers in adopting states, to oversee third-party service providers. UNVERIFIED adoption count: https://content.naic.org/sites/default/files/model-law-668.pdf
- **Comprehensive state privacy laws.** CCPA and most others exempt HIPAA PHI and GLBA-covered data, and a small agency often falls below their thresholds (UNVERIFIED for each state).
  - Washington's My Health My Data Act has no size threshold. It covers "consumer health data" that is not HIPAA PHI: https://app.leg.wa.gov/RCW/default.aspx?cite=19.373 (not fetched).
- **Colorado.** The AI Act (SB 24-205) was pushed to Jun 30, 2026. One practice guide reports it was replaced by SB 26-189 (automated decision-making technology), with enforcement stayed during the xAI litigation. UNVERIFIED: https://chambers.com/practice-guides/guides/artificial-intelligence-2026/usa-colorado/trends-and-developments
- **TCPA (47 CFR 64.1200)**, https://www.ecfr.gov/current/title-47/chapter-I/subchapter-B/part-64/subpart-L/section-64.1200
  - Telemarketing calls or texts using an autodialer, or an artificial or prerecorded voice, need prior express written consent.
  - Do Not Call rules apply, and calls are limited to 8am–9pm local time.
  - The FCC ruled in Feb 2024 that AI-generated voices are "artificial" voices under the TCPA: https://docs.fcc.gov/public/attachments/FCC-24-17A1.pdf (not fetched).
  - The one-to-one consent rule was vacated in *Insurance Marketing Coalition v. FCC* (11th Cir., Jan. 24, 2025): https://www.mofo.com/resources/insights/250130-eleventh-circuit-vacates-fcc-s-tcpa-one-to-one-consent-rule
  - CMS's own ban on unsolicited texts and calls (422.2264) is stricter and controls.
  - State mini-TCPAs exist, such as Florida's FTSA and Oklahoma's law (UNVERIFIED details).
- **FTC.** Section 5 covers deception. The Consumer Reviews and Testimonials Rule (16 CFR 465) bans fake or AI-generated reviews and testimonials: https://www.ecfr.gov/current/title-16/chapter-I/subchapter-D/part-465 (not fetched). Operation AI Comply (Sept 2024): https://www.ftc.gov/news-events/news/press-releases/2024/09/ftc-announces-crackdown-deceptive-ai-claims-schemes
  - FTC authority over the business of insurance is limited by McCarran-Ferguson (UNVERIFIED extent).

## 5. Concrete spec requirements

**Must refuse, or block at the tool layer:**

1. Sending any customer or prospect identifier or free-text note to the LLM (P0 above). MCP tools return pseudonyms and aggregates only, with cells under 11 suppressed.
2. Drafting cold-call scripts, unsolicited texts, voicemails or robocalls, social-media DMs, door-knocking or "drop-by" plans, or common-area approaches.
3. Drafting outreach to anyone the existing guard rejects. Tools must call `consent::check` and `decide` (`src-tauri/src/records/consent.rs:93`, `:113-116`), and bulk work may include only `Allowed`. Do-not-contact always wins (`consent.rs:586` test).
4. Health-status or income targeting, except SNP or D-SNP-eligible segments that the agent marks as such. Segmenting for OEP-themed outreach.
5. Exporting or sharing customer lists or leads with another agent, FMO or TPMO without a per-recipient written-consent record (422.2274(g)(4)).
6. Coverage, medical-necessity or claim predictions. Saying or implying CMS or Medicare endorsement. "Free" for a $0 premium. Plan names without the plan type. Cash or gift inducements over nominal value, or meals.
7. Fabricated testimonials or reviews.
8. Pitching non-health products (annuities, life) inside an MA appointment workflow.
9. Making up plan counts, Star Ratings, premiums or benefits. Facts must come from CMS plan-data tools with their source and contract year.

**Must show:**

- The TPMO disclaimer, exact §422.2267(e)(41) wording, on every beneficiary-facing electronic draft, with configured counts per county.
- On call-prep notes: "Read the TPMO disclaimer before discussing any benefits."
- On Star Rating mentions: overall rating, "out of 5 stars", the contract year, and the LPI icon text where it applies.
- When 1-800-MEDICARE appears: "available 24 hours a day, 7 days a week", plus TTY 1-877-486-2048.
- On plan-specific marketing drafts: "Requires carrier review/HPMS filing before use."
- On every Nura answer: "AI-generated; verify against carrier materials and Medicare.gov before sharing with a beneficiary."

**Must warn:**

- SOA must be on file before a personal marketing appointment, in writing if in person, valid 12 months, with a new SOA for any added product line. No 48-hour wait for CY2027 marketing from Oct 1, 2026.
- The 422.2274(c)(12) needs-assessment topics are not yet documented before enrollment.
- Call recording and 6-year retention apply to marketing and sales calls.
- The annual written opt-out notice is due for plan-business contacts.
- OEP window: Jan 1–Mar 31.
- Educational versus marketing event mode: no plan-specific content at educational events.

**Must log locally (vault, never sent):** what each tool returned, which pseudonyms were resolved, and which drafts were generated. The audit trail supports carrier oversight and CMS audits.

**Must not:** send messages to beneficiaries itself. Nura drafts and the agent sends. This keeps Nura from being a beneficiary-facing "online chat" and keeps the agent accountable.

The only code I looked at was the existing consent guard: `src-tauri/src/records/consent.rs:1`, `:93`, `:113-116`, `:134`. The repo has no `GLOSSARY.md` and no `docs/adr`.