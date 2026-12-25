using static P.Helpers;
using Renamed = P.Helpers;

// C# has no re-export. @na reexport
namespace Q
{
    public class B
    {
        int F()
        {
            var r1 = Helper(1); // @use Helper imported
            var r2 = Renamed.Helper(2); // @use Renamed alias
            new P.Box().Open(); // @use Open method
            return r1 + r2;
        }

        int G()
        {
            var Helper = 5; // @def shadow
            return Helper; // @use Helper shadow
        }
    }
}
