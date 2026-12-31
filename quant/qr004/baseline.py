"""Chance that a 60-second average settles at or above a strike (QR-004 Stage A).

Prices are integer USD cents and times integer milliseconds. The settlement average
is over the 60 whole seconds [T-60 s, T). Seconds already observed are known exactly.
Each later one is the current price plus a random walk with no drift, whose standard
deviation is `sigma` cents after one second (sigma * sqrt(h) after h seconds).

All later samples sit on one path, so an early move shifts every sample after it.
Write m for the samples still ahead when a move happens. The move is counted m times
in the sum, and its variance m*m times. With n samples left and f seconds to the next:

    first f seconds    counted n times          n*n * f
    each later second  counted n-1, ..., 1      (n-1)^2 + ... + 1^2

    Var(average) = sigma^2 * (n*n*f + n(n-1)(2n-1)/6) / 3600

Observed prices, the margin and the time weights are exact integers. Two things are
approximate: treating future prices as continuous Gaussian values, and the final
floating-point square root, division and erfc.
"""

import math


def _integer(value, name, low):
    if type(value) is not int or value < low:       # bool is not int here
        raise ValueError(f"{name} must be an integer of at least {low}")


def variance_ms(n, first_ms):
    """Variance of the sum of n future samples when sigma is 1, times 1000. Exact."""
    _integer(n, "n", 1)
    _integer(first_ms, "first_ms", 1)
    if n > 60:
        raise ValueError("at most 60 samples can remain")
    return n * n * first_ms + 1000 * (n * (n - 1) * (2 * n - 1) // 6)


def probability(prefix_cents, *, spot_cents, strike_cents, sigma, first_ms, comparison):
    """P(average >= strike), given the prices seen so far.

    prefix_cents  tuple of the settlement prices observed, oldest first, from T-60 s
                  with no holes. The caller must ensure every price was available.
    spot_cents    current price; ignored once all 60 samples are known
    sigma         cents per square-root second, zero or more
    first_ms      delay to the next sample; zero only when none remain
    comparison    "raw": average >= strike.
                  "half_up": average rounded half up to a cent >= strike, which is
                  the same as average >= strike - 0.5 cent.
    """
    if type(prefix_cents) is not tuple or len(prefix_cents) > 60:
        raise ValueError("prefix_cents must be a tuple of at most 60 prices")
    for price in prefix_cents:
        _integer(price, "every observed price", 1)
    _integer(spot_cents, "spot_cents", 1)
    _integer(strike_cents, "strike_cents", 1)
    if comparison not in ("raw", "half_up"):
        raise ValueError("comparison must be 'raw' or 'half_up'")
    try:
        valid = type(sigma) in (int, float) and math.isfinite(sigma) and sigma >= 0
    except OverflowError:
        valid = False
    if not valid:
        raise ValueError("sigma must be a finite number of at least zero")

    n = 60 - len(prefix_cents)
    _integer(first_ms, "first_ms", 1 if n else 0)
    if n == 0 and first_ms:
        raise ValueError("first_ms must be zero when no sample remains")
    if 0 < n < 60 and first_ms > 1000:
        raise ValueError("samples are 1000 ms apart, so an observed one is missing")

    # 60 x (expected average - threshold). Half a cent is 30 on this scale.
    margin = sum(prefix_cents) + n * spot_cents - 60 * strike_cents
    if comparison == "half_up":
        margin += 30
    if n == 0 or sigma == 0:
        return 1.0 if margin >= 0 else 0.0
    try:
        # Dividing in two steps keeps a tiny sigma from rounding the divisor to zero.
        z = margin / math.sqrt(variance_ms(n, first_ms) / 1000) / sigma
    except OverflowError:
        raise ValueError("inputs exceed floating-point range") from None
    return 0.5 * math.erfc(-z / math.sqrt(2))
