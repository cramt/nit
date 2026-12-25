package b

import (
	"example.com/c/a"
	al "example.com/c/a"
)

// Go has no re-export. @na reexport

func F() int {
	r1 := a.Helper(1) // @use Helper imported
	r2 := al.Other()  // @use Other alias
	var box a.Box
	box.Open() // @use Open method
	return r1 + r2
}

func G() int {
	a := 5   // @def shadow
	return a // @use a shadow
}
