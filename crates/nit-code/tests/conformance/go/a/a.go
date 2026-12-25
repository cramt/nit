package a

func Helper(x int) int { // @def imported @exported Helper
	return x + 1
}

func Other() int { // @def alias
	return 2
}

func hidden() int { // @private hidden
	return 4
}

type Box struct{} // @exported Box

func (b Box) Open() int { // @def method
	return hidden()
}
