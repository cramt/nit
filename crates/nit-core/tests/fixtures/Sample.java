package sample;

import java.util.List;

public class Sample implements Runnable {
    private static final int LIMIT = 10;
    private final List<String> items;

    public Sample(List<String> items) {
        this.items = items;
    }

    @Override
    public void run() {
        items.forEach(i -> System.out.println("é" + i));
    }

    interface Shape {
        double area();
    }

    enum Mode { FAST, SLOW }

    record Point(int x, int y) {}

    static <T> T first(List<T> list) {
        return list.get(0);
    }
}
