module A
  def self.helper(x) # @def imported @exported helper
    x + 1
  end
end

class Box
  def open # @def method
    hidden
  end

  private

  def hidden # @private hidden
    4
  end
end
