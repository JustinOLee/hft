---
name: resume-bullets
description: Turn this project's recorded accomplishments into 1 to 5 resume bullets, or update the record. Use when the user asks for resume bullets, a project summary for a job application, interview stories, or "what have we done so far".
argument-hint: "[1-5] [target role] | update"
---

The record is `docs/ACCOMPLISHMENTS.md`. Read it and its rules first.

## Bullets: `/resume-bullets N [role]`

1. Use N from 1 to 5. The default is 3. Fewer bullets means merging entries, not deleting the strongest ones.
2. If commits exist after "Covered through", say so and offer an update. Don't delay the bullets for it.
3. With a role, choose entries by their Skills line. With no role, start from the ready-made set.
4. Each bullet: a verb, what was built or found, how, and one measured result. At most about 30 words. No jargon a recruiter wouldn't know.
5. Open the evidence for every number you use and confirm it. Recount anything under "Project in numbers".
6. Keep it honest: say "directed AI agents" where the entry does, respect every Limits line, and never imply live trading or profit.
7. Return the bullets ready to paste, then one line per bullet naming its entries and the question an interviewer is most likely to ask.

## Update: `/resume-bullets update`

1. Run `git fetch`, then read merged work since "Covered through": `git log <revision>..origin/main --first-parent`, plus each pull request.
2. Add an entry, or improve an existing one, only for merged work or a finished result. Include negative results. Many tickets fit into one entry.
3. Every number needs a link to its evidence and a Limits line if it could be misread. If later work disproves an entry, correct it and say so.
4. Never renumber entries. Add new ones at the next free number.
5. Refresh "Project in numbers", "Covered through" and any ready-made bullet that changed.
6. The repository is public: no names, account details, private data or local paths.
7. Work on a branch and open a pull request.
