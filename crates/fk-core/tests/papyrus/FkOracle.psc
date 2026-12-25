ScriptName FkOracle extends FkBase Conditional
{Hard cases: every function is compared with the Creation Kit compiler}

import FkTools

FkOracle Property Friend Auto
Int Property Own = 7 Auto Conditional
Float fValue = 1.5
Int iValue
String sText = "a"
Bool bFlag = True
FkBase kBase

Function PropertyOrder()
	Friend.Count = Roll(1, 6)
	(Find(2) as FkOracle).Own = Roll(1, 6) + 1
	(Find() as FkOracle).Own += 2
	Friend.Friend.Speed = 3
	Friend.Speed *= 2
	Friend.Next = Find(3)
	Next.Next.Count = Next.Count
	Friend.Full = 5
	Friend.Full -= 1
	self.Own = 4
	self.Count += 1
	self.Friend = self
EndFunction

Function Inherited()
	Count = 5
	Count += Own
	Speed = Count
	Speed += 1
	Next.Notify()
	Next.Next.Notify("x")
	Full = Full + 1
	Own = Count
	String s = Title
	If Next
		Next = None
	EndIf
EndFunction

Function Arrays()
	Int[] a = new Int[5]
	FkBase[] b = new FkBase[3]
	a[0] = 1
	a[iValue] = Roll(1, 2)
	a[Roll(0, 1)] = Roll(1, 2)
	b[0] = self
	b[1] = Find()
	b[2].Count = 9
	Numbers = a
	Numbers[2] = 4
	Friend.Numbers[Roll(0, 4)] = a[0]
	iValue = a.Length + Friend.Numbers.Length
	iValue = a.Find(3) + b.RFind(self)
	fValue = a[0]
	If b[0]
		iValue = -a[0]
	EndIf
EndFunction

Bool Function Logic(FkBase k, Int i, Float f, String s)
	Bool r = k && k.Ready() || i && f > 1
	r = (i > 1 || f < 2) && !r
	r = !k
	r = !s && !(i == 2)
	r = k == None || None != k
	r = i == f
	r = s == i
	r = r == i
	r = i != 3 && s != "z"
	If k.Ready() && (r || bFlag)
		Return True
	ElseIf i
		Return k
	ElseIf s
		Return s
	EndIf
	Return i as Bool
EndFunction

Float Function Numbers2(Int i, Float f)
	fValue = i
	fValue = 1 + 2.5
	fValue = i * f - 3
	iValue = i % 4 - -2
	iValue = (f as Int) / 2
	iValue = -(i + 1)
	f = -f
	f /= 3
	f += i
	i *= 2
	i %= 5
	If f >= i
		i = f as Int
	EndIf
	Return i
EndFunction

String Function Strings(Int i, Float f, FkBase k)
	sText = "i=" + i + ", f=" + f + k
	sText += "!" + bFlag
	sText += i
	Notify(i, i)
	Notify(k, 2)
	Return i
EndFunction

Function Calls()
	Find(abDeep = False).Work()
	Measure(self, 2)
	Measure(afScale = 3, akOther = Find())
	Work()
	parent.Work()
	self.Work()
	Friend.Work()
	FkTools.Roll(1, 2)
	Roll(Roll(1, 2), Roll(3, 4))
	fValue = Measure(Find(Roll(1, 2)), Roll(5, 6))
	(Friend as FkBase).Notify(sText + 1)
	FkOracle o = Find() as FkOracle
	o.Calls()
EndFunction

Function Blocks(Int n)
	While n > 0
		Int x = n
		n -= 1
		If x == 3
			String x2 = "three"
			sText = x2
		Else
			Float x2 = 1.0
			fValue = x2
		EndIf
	EndWhile
	If n == 1
		Int y
		iValue = y
	ElseIf n == 2
		Bool y = True
		bFlag = y
	Else
		FkBase y
		kBase = y
	EndIf
	While Friend.Ready() && iValue < 10
		iValue += 1
	EndWhile
EndFunction

FkOracle Function Casts(FkBase k)
	FkBase up = self
	FkOracle down = k as FkOracle
	kBase = down
	String s = 5 as String
	Int i = "7" as Int
	Float f = bFlag as Int
	Bool b = 1.0
	Return down
EndFunction

Function NoResult()
	Notify(Work())
	kBase = Friend.Work()
	Bool b = Work()
EndFunction

Int Function Pick(Int a = 3, Float b = 2.0, String c = "q") global
	If a > b
		Return Pick(a - 1)
	EndIf
	Return Pick(b = a, a = 0) + 1
EndFunction

Function Work()
	parent.Work()
	GotoState("Busy")
	If GetState() == "Busy"
		GotoState("")
	EndIf
	Friend.GotoState("Idle")
EndFunction

Auto State Idle
EndState

State Busy
	Function Work()
		GotoState("Idle")
	EndFunction
	Event OnPing(FkBase akSender)
		akSender.Notify()
	EndEvent
	Event OnBeginState()
		iValue = 0
	EndEvent
EndState

State Idle
	Function Work()
		iValue += 1
	EndFunction
EndState
