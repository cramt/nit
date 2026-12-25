package sample

import (
	"fmt"
	"strings"
)

const Limit = 10

var counter int

type Shape interface {
	Area() float64
}

type Rect struct {
	W, H float64
}

type ID = string

func (r Rect) Area() float64 { return r.W * r.H }

func (r *Rect) Scale(by float64) {
	r.W *= by
	r.H *= by
}

func Describe(s Shape) string {
	return strings.ToUpper(fmt.Sprintf("área %v", s.Area()))
}
