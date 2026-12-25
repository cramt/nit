using System;
using System.Collections.Generic;

namespace Sample
{
    public interface IShape
    {
        double Area();
    }

    public enum Mode { Fast, Slow }

    public struct Point
    {
        public int X;
        public int Y { get; set; }
    }

    public class Rect : IShape
    {
        private readonly double _w, _h;
        public const int Limit = 10;

        public Rect(double w, double h) { _w = w; _h = h; }

        public double Area() => _w * _h;

        public static Rect Square(double s)
        {
            return new Rect(s, s);
        }

        public event EventHandler Changed;
        public delegate void Callback(string séance);
    }

    public record Person(string Name, int Age);
}
