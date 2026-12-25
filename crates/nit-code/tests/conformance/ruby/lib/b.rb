require_relative "a"

# Ruby has no import names: no alias, no re-export. @na alias @na reexport
r1 = A.helper(1) # @use helper imported
Box.new.open # @use open method

def g
  helper = 5 # @def shadow
  helper # @use helper shadow
end
