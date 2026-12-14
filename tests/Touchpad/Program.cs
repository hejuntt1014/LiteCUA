using LiteControl;
using Frame = LiteControl.PrecisionPad.Frame;
using Kind = LiteControl.PadRecognizer.Kind;

var normal = new PadSettings(true, true, true, false, true, true, true, 10);
static Frame Touch(double y = 5, bool button = false, uint id = 1, bool right = false) =>
    new(1, new(id, 15, y, right), default, button);
static Frame Pair(double y, double? second = null) => new(2, new(1, 15, y), new(2, 30, second ?? y), false);
var up = new Frame(0, default, default, false, true);
void Check(string name, PadSettings settings, int[] expected, params Frame[] frames)
{
    var reader = new PadRecognizer(settings);
    var events = new List<int>();
    long now = 0;
    foreach (var frame in frames)
    {
        var action = reader.Feed(frame, now);
        if (action is { } a) events.Add(a.Type == Kind.Wheel ? a.Delta : (int)a.Type);
        now += 25;
    }
    if (!events.SequenceEqual(expected)) throw new Exception(name + " received " + string.Join(",", events));
    Console.WriteLine("PASS " + name);
}
Check("tap",normal,[1],Touch(),Touch(),up);
Check("button release while resting",normal,[2],Touch(),Touch(button:true),Touch(),up);
Check("lift at release",normal,[2],Touch(),Touch(button:true),up);
Check("right zone",normal,[],Touch(button:true,right:true),up);
Check("tap disabled",normal with { Tap=false },[],Touch(),up);
Check("scroll disabled",normal with { Pan=false },[],Pair(5),Pair(10),up);
Check("changed contact",normal,[],Touch(),Touch(id:2),up);
Check("drag is not a click",normal,[],Touch(),Touch(17,true),Touch(),up);
Check("invalid frame",normal,[],Touch(),new Frame(0,default,default,false,false,true),Touch(),up);
Check("smooth pan and direction change",normal,[120,120,-120],Touch(),Pair(5),Pair(6),Pair(7),Pair(8),Pair(10),Pair(7),Touch(),up);
Check("reversed",normal with {Reverse=true},[-120],Pair(5),Pair(8),up);
Check("pinch and lift",normal,[],Pair(5),Pair(9,1),Touch(),up);
Check("long press",normal,[],Enumerable.Repeat(Touch(),16).Append(up).ToArray());
Check("two taps",normal,[1,1],Touch(),up,Touch(),up);
