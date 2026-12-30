from shop.price import discount, total


def test_discount():
    assert discount(200, 10) == 180


def test_total_without_a_code():
    assert total([{"price": 5, "count": 2}]) == 10
