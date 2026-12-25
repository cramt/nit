require "json"

module Sample
  LIMIT = 10

  class Store < Base
    attr_reader :items

    def initialize(items = [])
      @items = items
    end

    def self.build(*args)
      new(args)
    end

    def each(&block)
      items.each { |i| block.call(i, "ü") }
    end

    alias_method :every, :each

    private

    def secret?
      LIMIT > items.size
    end
  end

  def helper(x) = x + 1
end

Store = Sample::Store
