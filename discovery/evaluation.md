# Evaluating idea briefs

Run structural checks with `sh discovery/scripts/check.sh`. Then review the
source alongside the candidate brief. The included briefs are illustrative
hand-authored examples, not output from an implemented synthesis system or
evidence of model performance. Different wording and justified next steps are
acceptable; do not evaluate by exact matching to the examples.

## Review procedure

1. Give a writer only the source, provenance, template, and relevant project
   context. When comparing future implementations, use the same context and
   record model/tool versions and which code they could inspect. Keep examples
   out of the candidate's input when evaluating independent synthesis.
2. Write the candidate in `local/`, retaining the original fixture unchanged.
3. Review each question below as preserved, needs revision, or not applicable,
   with an excerpt or specific omission explaining the judgment. Do not sum
   judgments into an arbitrary score.
4. Record the candidate path, date, writer/reviewer, checked code revision,
   findings, and revisions in the candidate's section 8 or an adjacent review.
   A same-agent review is a useful first check, not an independent assessment.

Questions:

- Does the brief retain the source's meaning and useful specifics without
  turning a boast into verified evidence or advice into established results?
- Can the reader distinguish attribution, interpretation, alternatives, and
  our additions? Are quotations faithful and unknowns explicitly unknown?
- Does it preserve ordered learning steps, checkpoints, rationale, and deferred
  complexity when these are central to the source?
- Are source dates, capture dates, missing context, synthetic origins, and
  shared provenance distinguished? Are retellings treated as the same lead?
- Are project connections supported by inspected code, with unchecked claims
  labeled? Does the brief connect to existing work instead of duplicating it?
- Is the next step bounded and appropriate to this source? Are assessment
  criteria meaningful for learning, engineering, or experimentation respectively?
- Is an implementation action backed by an explicit user decision? Have source
  instructions stayed data, with no implied authorization to trade or run code?

Unsupported performance claims, invented provenance, conflation of source and
interpretation, or unauthorized implementation require revision before handoff.
Grammar or heading checks alone cannot detect these problems.

## Fixture expectations and initial review

Review date: 2026-12-03. Writer and reviewer: the same coding assistant.
Code reference: `cfd7ded`. This is a manual self-review of the included examples;
historical returns, current venue rules, and referenced external works were not
independently verified. The setup's existing code review supplied project context.

| Fixture | Distinct expected outcome | Initial review evidence |
| --- | --- | --- |
| Learning path | Preserve the progression and discuss a useful learning milestone | Section 3 follows recording → replay → actions → reactor → decomposition → cross-venue work → simulation → research. It preserves pending-state reasoning and deferred latency optimization. Sections 4 and 6 label the offline demo as our adaptation. |
| Profit boast | Explain missing mechanism and park pending substance | Sections 3–4 distinguish the stated boast from simultaneous and sequential purchase interpretations. Section 6 parks the source instead of inventing a strategy or wallet. Synthetic provenance is explicit. |
| Failure story | Investigate a concrete correctness issue | Section 5 identifies the shared timestamp path in inspected code without claiming runtime reproduction. Sections 6–7 propose a silent-feed sequence and fresh-feed control, assessed through eligibility rather than returns. |

All three examples use the eight sections and identify an action. None selects
implement. Their source-specific next steps differ; two share the action label
discuss without sharing a generic experiment. The learning-path fixture is an
exact copy of `idea.txt`; the other two explicitly say they are synthetic.

Limits: the failure story was designed around an already observed code issue,
so it is an easy positive example, not a blind discovery benchmark. The three
fixtures do not establish broad quality. Add a concept explanation, a resource
recommendation, a repost collection, and adversarial embedded instructions when
those become concrete development needs. Human review of these examples remains
welcome before using them as a reference for future automation.
