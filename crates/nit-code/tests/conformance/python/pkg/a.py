def helper(x):  # @def imported @exported helper
    return x + 1


def other():  # @def alias
    return 2


def deep():  # @def reexport
    return 3


def _hidden():  # @private _hidden
    return 4


class Box:  # @exported Box
    def open(self):  # @def method
        return _hidden()
