"""Prices for the basket page."""


def discount(amount, percent):
    if percent < 0 or percent > 100:
        raise ValueError("percent must be 0 to 100")
    return amount * (100 - percent) / 100


def total(items, percent=0):
    result = 0
    for item in items:
        result += item["price"] * item["count"]
    return discount(result, percent)


def label(items, percent=0):
    return f"{len(items)} items, {total(items, percent)} EUR"
