#include <string>
#include <vector>

#define LIMIT 10

namespace sample {

enum class Mode { Fast, Slow };

struct Point {
  int x;
  int y = 0;
};

template <typename T>
class Store {
 public:
  explicit Store(std::vector<T> items) : items_(std::move(items)) {}
  virtual ~Store() = default;
  const T& get(size_t i) const { return items_[i]; }
  static Store empty();

 private:
  std::vector<T> items_;
};

template <typename T>
Store<T> Store<T>::empty() { return Store<T>({}); }

typedef unsigned long Id;
using Name = std::string;

inline int helper(int x) { return x + LIMIT; }

union Bits {
  int i;
  float f;
};

}  // namespace sample

int main() { return sample::helper(1); /* é */ }
