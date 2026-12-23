import unittest

from orders import discount, subtotal, total


class OrdersTest(unittest.TestCase):
    def test_subtotal(self):
        self.assertEqual(subtotal([(1200, 2), (300, 1)]), 2700)

    def test_discount_at_threshold(self):
        self.assertEqual(discount(10000), 9000)

    def test_discount_below_threshold(self):
        self.assertEqual(discount(9999), 9999)

    def test_total_with_shipping(self):
        self.assertEqual(total([(1000, 2)]), 2800)


if __name__ == "__main__":
    unittest.main()
