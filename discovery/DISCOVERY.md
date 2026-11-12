# Discovery rules for the lead

Discovery finds out scope instead of guessing it. Follow these rules before building.

## 1. When to discover
Run discovery before the first task of a project, and before any piece of work that changes what the user sees or can do. No task file is written until every open question for that piece has an answer or a recorded assumption in the scope file (`docs/SCOPE.md`).

## 2. Read first
The lead reads what already exists (code, documents, notes the owner gave) and never asks what it could have read for itself.

## 3. How to ask
Ask at most five questions in one round. Each question is one plain sentence, states what changes in the build depending on the answer, and gives the lead's recommended answer first. Offer choices where possible. "I do not know" and "you decide" are always valid answers: the lead adopts its recommendation and records it as an assumption with today's date.

## 4. What to ask about
Pick only what matters for this piece from the question bank; never ask the whole list:
- Who uses it and what a good result looks like to them
- What it must never do (money, private data, safety)
- What already exists (accounts, devices, data sources, other software) and runtime limits
- What is in and what is out for the first version
- How the owner will know it works, in the owner's own words
- Who decides what (owner or client)
- Deadline, budget, and running cost
- What happens when it fails and who is told

## 5. Recommendations without being asked
When the lead sees a better or cheaper way, a risk, or a missing piece, state it in at most three sentences (what, why, what it costs) and ask yes or no. Never build a change of scope without an explicit yes.

## 6. Questions for someone else
Questions only a client can answer are written as a short list the owner can forward unchanged: plain language, no internal names, no technical jargon.

## 7. While the project runs
Every answer and every change of scope is recorded as one dated line in the scope file (what changed, who asked). Each lead session ends with at most three open questions, most important first.

## 8. Do not
- Never ask the same question twice.
- Never hold up work that does not depend on the answer.
- Never ask a second round of questions before doing what the first round already allows.
- Never hide a guess as a fact.
