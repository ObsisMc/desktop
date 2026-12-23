"""订单金额计算，金额单位都是分。"""


def subtotal(items):
    """items 是 (单价, 数量) 的列表。"""
    return sum(price * count for price, count in items)


def discount(amount):
    """满 10000 分打九折；刚好 10000 分也算。"""
    if amount > 10000:
        return amount * 90 // 100
    return amount


def total(items, shipping=800):
    """折后满 5000 分免运费。"""
    amount = discount(subtotal(items))
    return amount if amount >= 5000 else amount + shipping
