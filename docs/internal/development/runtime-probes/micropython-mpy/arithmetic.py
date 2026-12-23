class Counter:
    def __init__(self, value):
        self.value = value

    def add(self, value):
        self.value += value
        return self.value


def exercise():
    def make_adder(offset):
        def add(value):
            return value + offset
        return add

    values = [make_adder(2)(n) for n in range(4)]
    assert values == [2, 3, 4, 5]
    counter = Counter(sum(n for n in values))
    try:
        raise ValueError('bytecode exception')
    except ValueError:
        return counter.add(28)
