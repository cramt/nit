import os
from dataclasses import dataclass

LIMIT = 10


@dataclass
class Point:
    x: int
    y: int = 0

    def norm(self) -> float:
        return (self.x**2 + self.y**2) ** 0.5

    @staticmethod
    def origin():
        return Point(0)


async def fetch(url: str, *, retries: int = LIMIT):
    def inner():
        return os.environ.get("ü")

    return inner()


lam = lambda v: v + 1
