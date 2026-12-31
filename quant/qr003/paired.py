"""Paired Brier comparison of two probability forecasts with day-level uncertainty.

One row is one market: ``(market_id, day, y, p_base, p_fast)``, with ``day`` the
sampled UTC day chosen by the caller. A positive improvement favors the fast
forecast. Whole days are resampled because markets within a day are correlated;
regimes lasting longer than a day can still make the interval too narrow, and an
interval over few days is only descriptive. Nothing here decides promotion.
"""

import math
import random
import re
from datetime import date

_DAY = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")


def summarize(rows, *, draws=2000, seed=4003):
    """Point estimates and a 95% day-bootstrap interval, as a JSON-ready dict.

    With one day there is nothing to resample: ``ci95`` is None and ``draws``,
    the number of draws used, is 0. Raises ValueError for any invalid input.
    """
    if type(draws) is not int or draws < 2:
        raise ValueError(f"draws must be an integer of at least 2, got {draws!r}")
    if type(seed) is not int:
        raise ValueError(f"seed must be an integer, got {seed!r}")

    days = {}  # day -> [(base loss, fast loss)], filled in (day, ID) order
    checked = sorted(_checked(rows), key=lambda row: (row[1], row[0]))
    if not checked:
        raise ValueError("no rows")
    for _, day, y, p_base, p_fast in checked:
        days.setdefault(day, []).append(((p_base - y) ** 2, (p_fast - y) ** 2))

    losses = [pair for pairs in days.values() for pair in pairs]
    totals = [(math.fsum(base - fast for base, fast in pairs), len(pairs))
              for pairs in days.values()]
    markets, count = len(losses), len(days)

    ci95, used = None, 0
    if count > 1:
        rng = random.Random(seed)  # local, so the global generator is untouched
        values = sorted(
            aggregate(totals, [rng.randrange(count) for _ in range(count)])
            for _ in range(draws))
        ci95, used = [quantile(values, 0.025), quantile(values, 0.975)], draws

    return {
        "markets": markets,
        "days": count,
        "brier_base": math.fsum(base for base, _ in losses) / markets,
        "brier_fast": math.fsum(fast for _, fast in losses) / markets,
        "improvement": math.fsum(base - fast for base, fast in losses) / markets,
        "equal_day_improvement": math.fsum(total / size for total, size in totals) / count,
        "ci95": ci95,
        "draws": used,
        "seed": seed,
    }


def aggregate(day_totals, picks):
    """Market-weighted mean difference over the picked days, repeats included.

    ``day_totals`` holds ``(summed loss difference, markets)`` per day and
    ``picks`` indexes into it.
    """
    return (math.fsum(day_totals[i][0] for i in picks)
            / sum(day_totals[i][1] for i in picks))


def quantile(ordered, q):
    """Linear interpolation at position ``q * (len - 1)`` of a sorted list."""
    position = q * (len(ordered) - 1)
    low = math.floor(position)
    high = math.ceil(position)
    return ordered[low] + (ordered[high] - ordered[low]) * (position - low)


def _checked(rows):
    """Yield validated rows. A bad row fails the call; neither side is dropped."""
    try:
        rows = iter(rows)
    except TypeError:
        raise ValueError("rows must be an iterable of rows") from None
    seen = set()
    for row in rows:
        if not isinstance(row, (tuple, list)) or len(row) != 5:
            raise ValueError(f"row must be (market_id, day, y, p_base, p_fast), got {row!r}")
        market_id, day, y, p_base, p_fast = row
        if not isinstance(market_id, str) or not market_id:
            raise ValueError(f"market_id must be a nonempty string, got {market_id!r}")
        if market_id in seen:
            raise ValueError(f"duplicate market_id {market_id!r}")
        seen.add(market_id)
        _check_day(day)
        if type(y) is not int or y not in (0, 1):
            raise ValueError(f"{market_id}: label must be integer 0 or 1, got {y!r}")
        for p in (p_base, p_fast):
            # The range test is also False for NaN and both infinities.
            if type(p) not in (int, float) or not 0 <= p <= 1:
                raise ValueError(f"{market_id}: probability must be in [0, 1], got {p!r}")
        yield market_id, day, y, p_base, p_fast


def _check_day(day):
    # fromisoformat alone also accepts 20260105 and week dates, hence the pattern.
    if isinstance(day, str) and _DAY.fullmatch(day):
        try:
            date.fromisoformat(day)
            return
        except ValueError:
            pass
    raise ValueError(f"day must be a real date written YYYY-MM-DD, got {day!r}")
