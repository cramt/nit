<?php
namespace P;

class Box
{
    public function open(): int // @def method @exported open
    {
        return $this->hidden();
    }

    private function hidden(): int // @private hidden
    {
        return 4;
    }
}
