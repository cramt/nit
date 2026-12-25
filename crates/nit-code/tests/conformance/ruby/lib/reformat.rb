require_relative "a"

def total
  [
    A.helper(1),
    A.helper(2)
  ].max
end
