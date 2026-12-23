"""Check whole-second BRTI history against settled KXBTC15M markets."""
import argparse
import json
from datetime import datetime
from decimal import Decimal, ROUND_HALF_UP
from pathlib import Path


def mean(values):
    return (sum(values) / len(values)).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)


def compare(directory):
    prices = {}
    for path in sorted(directory.glob("history*.json")):
        for tick in json.loads(path.read_text())["data"]["payload"]:
            stamp = tick["time"]
            if stamp % 1000:
                continue
            value = Decimal(tick["value"])
            if not value.is_finite() or value <= 0 or stamp in prices:
                raise ValueError(f"invalid or duplicate whole-second tick {stamp}")
            prices[stamp] = value
    if not prices:
        raise ValueError("missing history")
    markets = json.loads((directory / "settled.json").read_text())["markets"]
    seen = set()
    matches = checked = incomplete = 0
    for market in markets:
        if not market["ticker"].startswith("KXBTC15M-") or market["ticker"] in seen:
            raise ValueError("wrong series or duplicate market")
        seen.add(market["ticker"])
        close = int(datetime.fromisoformat(market["close_time"].replace("Z", "+00:00")).timestamp()) * 1000
        samples = [prices.get(t) for t in range(close - 60000, close, 1000)]
        if all(x is None for x in samples):
            continue
        if None in samples or market.get("expiration_value") is None:
            incomplete += 1
            continue
        checked += 1
        diff = mean(samples) - Decimal(market["expiration_value"])
        matches += diff == 0
        if diff:
            print(market["ticker"], "reconstructed minus reported USD", diff)
    print(f"{len(prices)} whole seconds, {matches}/{checked} exact matches, {incomplete} partial windows")
    if not checked:
        raise ValueError("no complete overlaps")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    compare(parser.parse_args().directory)
