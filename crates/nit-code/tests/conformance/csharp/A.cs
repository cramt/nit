namespace P
{
    public static class Helpers // @def alias @exported Helpers
    {
        public static int Helper(int x) // @def imported @exported Helper
        {
            return x + 1;
        }

        private static int Hidden() // @private Hidden
        {
            return 4;
        }
    }

    public class Box
    {
        public int Open() // @def method
        {
            return 1;
        }
    }
}
