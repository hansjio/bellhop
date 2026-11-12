# Discovery Question Bank

Use this question bank to select relevant questions during discovery before building. Pick only what applies to the piece of work in hand.

## 1. Who uses it and what a good result looks like to them
- **Q1:** Who will be the primary day-to-day user of this system?
  - *Why it matters:* Determines layout complexity, access levels, and language.
  - *Recommended default:* A single non-technical operator using a standard desktop browser.
- **Q2:** What exact action marks a successful session for the user?
  - *Why it matters:* Defines the core user journey and milestone criteria.
  - *Recommended default:* The user submits a form and receives an instant confirmation summary on screen.

## 2. What it must never do (money, private data, safety)
- **Q3:** May the system process financial payments or hold payment credentials?
  - *Why it matters:* Dictates compliance obligations, security posture, and legal risk.
  - *Recommended default:* No; payments are handled off-platform without local credential storage.
- **Q4:** What sensitive information must never appear in unencrypted logs or exports?
  - *Why it matters:* Protects user privacy and prevents data leakage into source control.
  - *Recommended default:* Passwords, personal phone numbers, and private notes stay out of logs.

## 3. What already exists and the limits of the place it runs
- **Q5:** On what operating system and environment will this run?
  - *Why it matters:* Sets file path conventions, process managers, and platform scripts.
  - *Recommended default:* Standard Windows desktop or local server.
- **Q6:** Does the build connect to an existing database or external API?
  - *Why it matters:* Affects schema migrations, network dependencies, and testing mocks.
  - *Recommended default:* Uses a local SQLite database or JSON file with no external API calls.
- **Q7:** Are there network or proxy restrictions on the host machine?
  - *Why it matters:* Avoids building features that rely on unrestricted outbound internet access.
  - *Recommended default:* The machine has restricted internet; the app must run locally.

## 4. What is in and what is out for the first version
- **Q8:** Should user authentication and multi-user login be in version one?
  - *Why it matters:* Auth infrastructure adds significant implementation overhead.
  - *Recommended default:* Out for version one; single trusted local access.
- **Q9:** Is automated data export (such as CSV download) required at launch?
  - *Why it matters:* Clarifies data portability requirements early.
  - *Recommended default:* In for simple CSV export; complex report formats deferred.
- **Q10:** Is custom UI styling or dark mode needed in version one?
  - *Why it matters:* Visual polish should not delay core functional delivery.
  - *Recommended default:* Out for version one; clean functional default styling.

## 5. How the owner will know it works, in the owner's words
- **Q11:** What plain test will convince you the first milestone is working?
  - *Why it matters:* Connects acceptance directly to the owner's mental model.
  - *Recommended default:* Submitting a sample entry and seeing it appear correctly in the summary table.
- **Q12:** How will verification be performed without developer tools?
  - *Why it matters:* Ensures tests can be conducted by non-developers.
  - *Recommended default:* Navigating the local interface directly in a standard web browser.

## 6. Who decides what (owner or client)
- **Q13:** Does visual layout sign-off come from you or a third-party client?
  - *Why it matters:* Determines review cadence and feedback cycles.
  - *Recommended default:* The owner approves visual layout directly.
- **Q14:** Are workflow rules decided internally or required to match client specs?
  - *Why it matters:* Governs flexibility when edge cases arise.
  - *Recommended default:* The owner sets workflow rules internally.

## 7. Deadline, budget and running cost
- **Q15:** Is there a fixed date when this must be operational?
  - *Why it matters:* Enables aggressive scope trimming if time is constrained.
  - *Recommended default:* Target two weeks by deferring non-essential features.
- **Q16:** What is the maximum acceptable recurring monthly hosting cost?
  - *Why it matters:* Prevents architectural choices that incur ongoing subscription fees.
  - *Recommended default:* Zero additional cost; run on existing local infrastructure.

## 8. What happens when it fails and who is told
- **Q17:** When an operation fails, how should the error appear to the user?
  - *Why it matters:* Balances technical clarity with friendly user guidance.
  - *Recommended default:* Show a concise explanation on screen and log details to a local file.
- **Q18:** Should unexpected crashes trigger automated notifications to anyone?
  - *Why it matters:* Prevents unauthorized automated outbound messaging.
  - *Recommended default:* No external notifications; errors are inspected via local log files.
- **Q19:** How should the system respond to invalid form inputs?
  - *Why it matters:* Prevents dirty data while preserving user input during corrections.
  - *Recommended default:* Reject save, highlight the faulty fields, and keep entered text intact.

---

## Worked Example: Small Sports Club Booking Page

### Five Questions Asked
1. **Users:** Who books slots, and do they need accounts? *(Recommended: Members book by entering their name and phone number; no login required for v1.)*
2. **Limits:** How many slots can one person book per week? *(Recommended: Maximum 2 slots per member per week.)*
3. **Payments:** Should the page accept online payments? *(Recommended: No online payments; fee collected in person at the club.)*
4. **Failure:** What happens if two people submit the same court slot at the same time? *(Recommended: First save succeeds; second receives an instant "Slot just taken" notice.)*
5. **Acceptance:** How will you test that the booking page works? *(Recommended: Open on a phone, book a Saturday court, and check the admin schedule shows it.)*

### Owner's Answers
1. "Agree. Just name and mobile number. No passwords for members."
2. "Let them book up to 3 slots per week."
3. "Agree, pay at the clubhouse."
4. "Agree, first one wins and the other gets an alert."
5. "Yes, if I can book on my mobile and see it on the club tablet, it is done."

### Resulting Scope Lines (in `docs/SCOPE.md`)
- **Users:** Club members booking sports courts via mobile or desktop.
- **Must do:** Allow booking by name and mobile number; enforce maximum 3 slots per member per week; instant clash alert if slot is taken.
- **Must never do:** Store payment card details or handle monetary transactions online.
- **Out for now:** Member user accounts, passwords, and online credit card payments.
- **Decisions:** 2026-11-12 | Weekly booking limit set to 3 slots per member | Owner.
