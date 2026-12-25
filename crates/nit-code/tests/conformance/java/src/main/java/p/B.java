package p;

import static p.A.helper;

// Java has no import alias and no re-export. @na alias @na reexport
public class B {
    int f() {
        int r1 = helper(1); // @use helper imported
        new Box().open(); // @use open method
        return r1;
    }

    int g() {
        int helper = 5; // @def shadow
        return helper; // @use helper shadow
    }
}
