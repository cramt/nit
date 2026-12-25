package p;

public class A { // @exported A
    public static int helper(int x) { // @def imported @exported helper
        return x + 1;
    }

    private static int hidden() { // @private hidden
        return 4;
    }
}
