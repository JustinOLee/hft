"""QR-002a forecast inputs at a fixed cutoff. Prices in integer USD cents."""

import math

CUTOFF_BEFORE_CLOSE_MS = 30_000
WARMUP_S = 900  # one-second changes ending at the cutoff
PREFIX = 31     # whole seconds T-60 through T-30


def build(ticks, *, close_ms, clock):
    """Forecast inputs knowable at close_ms - 30 s, or why there are none.

    `ticks` holds (calculation_ms, receipt_ms_or_None, price_cents) on a common
    synthetic clock. `clock` picks what makes a tick available: its calculation
    label alone ("source") or calculation and receipt by the cutoff ("receipt").

    Returns status and clock, plus prefix_cents, sigma_900 and sigma_60 when the
    status is "ok". The first failing second, oldest first, decides an
    exclusion. Raises ValueError for a bad clock, close or timestamp.
    """
    if clock not in ("source", "receipt"):
        raise ValueError("clock must be 'source' or 'receipt'")
    if type(close_ms) is not int or close_ms % 1000:
        raise ValueError("close_ms must be a whole second in integer milliseconds")
    cutoff = close_ms - CUTOFF_BEFORE_CLOSE_MS
    grid = range(cutoff - WARMUP_S * 1000, cutoff + 1, 1000)

    # Every timestamp is checked before any exclusion is decided, so a malformed
    # one raises wherever it sits in the input.
    required = {}
    for calculation, receipt, price in ticks:
        if type(calculation) is not int or not (receipt is None or type(receipt) is int):
            raise ValueError("timestamps must be integer milliseconds")
        if calculation in grid:
            required.setdefault(calculation, []).append((receipt, price))

    prices = []
    for second in grid:
        entries = required.get(second)
        if not entries:
            return {"status": "missing", "clock": clock}
        if clock == "source":
            visible = [price for _, price in entries]
        else:
            # Impossible on a common clock, so nothing at this second is trusted.
            if any(r is not None and r < second for r, _ in entries):
                return {"status": "clock_order", "clock": clock}
            visible = [price for r, price in entries if r is not None and r <= cutoff]
        if not visible:
            unknown = any(r is None for r, _ in entries)
            return {"status": "unknown_receipt" if unknown else "late", "clock": clock}
        if len(visible) > 1:
            return {"status": "duplicate", "clock": clock}
        if type(visible[0]) is not int or visible[0] <= 0:
            return {"status": "invalid_price", "clock": clock}
        prices.append(visible[0])

    squares = [(b - a) ** 2 for a, b in zip(prices, prices[1:])]
    return {
        "status": "ok",
        "clock": clock,
        "prefix_cents": tuple(prices[-PREFIX:]),
        "sigma_900": math.sqrt(sum(squares) / WARMUP_S),
        "sigma_60": math.sqrt(sum(squares[-60:]) / 60),
    }
