from pkg.a import helper, other as renamed, Box
from pkg.reexp import deep

r1 = helper(1)  # @use helper imported
r2 = renamed()  # @use renamed alias
r3 = deep()  # @use deep reexport


def f():
    helper = 5  # @def shadow
    return helper  # @use helper shadow


box = Box()
box.open()  # @use open method
