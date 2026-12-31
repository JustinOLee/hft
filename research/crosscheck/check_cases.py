"""Check actual simulator fills against the hand calculations in cases.py.

    python3 -B research/crosscheck/check_cases.py CASES_DIR [OTHER_OUTPUT_DIR]

The optional directory holds case.NAME.matched.jsonl for each synthetic case.
"""

import os
import sys

import cases
import compare


def check(root, other=None):
    checked = 0
    for name, case in cases.CASES.items():
        paths = {q: os.path.join(root, name, f"ours-{q}.jsonl") for q in ("front", "back")}
        if other:
            paths["other"] = os.path.join(other, f"case.{name}.matched.jsonl")
        for run, path in paths.items():
            actual = compare.load(path)
            if set(actual) != set(range(1, len(case["orders"]) + 1)):
                raise ValueError(f"{name} {run}: wrong order IDs")
            expected = case["want"][run]
            for i, row in actual.items():
                fills = expected[i - 1] if i <= len(expected) else []
                want = [[(cases.START * 1000 + ms) * cases.MS, size, px] for ms, size, px in fills]
                if not compare.exact(want, row["fills"]):
                    raise ValueError(f"{name} {run}: unexpected fills for order {i}")
            checked += 1
    print(f"{checked} synthetic comparisons passed")


if __name__ == "__main__":
    check(*sys.argv[1:])
