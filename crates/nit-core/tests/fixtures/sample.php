<?php

namespace Sample;

use Other\Thing as Alias;

const LIMIT = 10;

interface Shape
{
    public function area(): float;
}

trait Describes
{
    public function describe(): string
    {
        return static::class . " é";
    }
}

enum Mode: string
{
    case Fast = 'fast';
}

abstract class Rect implements Shape
{
    use Describes;

    const SIDES = 4;
    private float $w = 0;

    public function __construct(private float $h) {}

    public function area(): float
    {
        return $this->w * $this->h;
    }

    public static function square(float $s): static
    {
        return new static($s);
    }
}

function helper(int $x): int
{
    return $x + LIMIT;
}
?>
<p><?= helper(1) ?></p>
