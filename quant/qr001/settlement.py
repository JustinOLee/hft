"""Offline QR-001 reference calculations. Prices in integer USD cents."""

from dataclasses import dataclass
from fractions import Fraction


@dataclass(frozen=True)
class Tick:
    source_ms: int
    receipt_ms: int
    cents: int


def projection(ticks, *, close_ms, as_of_ms, observed, include_close=False):
    """Exact mean in cents if the last available price persists.

    The synthetic clock is synchronized. Take observed from the sampling
    schedule. Counting available rows could hide a missing final tick.
    include_close selects the alternative grid shifted forward one second.
    """
    if any(type(x) is not int for x in (close_ms, as_of_ms, observed)):
        raise ValueError("integer milliseconds and sample count required")
    if close_ms % 1000 or not 1 <= observed <= 60 or type(include_close) is not bool:
        raise ValueError("invalid grid or prefix length")
    start = close_ms - (59 if include_close else 60) * 1000
    end = start + 60_000
    prices = {}
    for tick in ticks:
        if type(tick.receipt_ms) is not int:
            raise ValueError("invalid receipt time")
        if tick.receipt_ms > as_of_ms:
            continue
        t = tick.source_ms
        if type(t) is not int or t > tick.receipt_ms:
            raise ValueError("invalid calculation time on synthetic clock")
        if not start <= t < end or t % 1000:
            continue
        if type(tick.cents) is not int or tick.cents <= 0:
            raise ValueError("invalid price")
        if t in prices:
            raise ValueError("duplicate calculation time")
        prices[t] = tick.cents

    expected = range(start, start + observed * 1000, 1000)
    if prices.keys() != set(expected):
        raise ValueError("available ticks differ from expected prefix")
    return Fraction(sum(prices.values()) + (60 - observed) * prices[expected[-1]], 60)


def rounded_cents(mean: Fraction, *, policy: str) -> int:
    """Sensitivity analysis for positive means. No default venue tie policy."""
    if not isinstance(mean, Fraction) or mean <= 0 or policy not in ("half_up", "half_even"):
        raise ValueError("expected positive exact mean and explicit rounding policy")
    floor, remainder = divmod(mean.numerator, mean.denominator)
    twice = 2 * remainder
    if twice == mean.denominator:
        return floor + int(policy == "half_up" or floor % 2 == 1)
    return floor + int(twice > mean.denominator)
