package b

import "example.com/c/a"

func Total() int {
	return max(
		a.Helper(1),
		a.Helper(2))
}
