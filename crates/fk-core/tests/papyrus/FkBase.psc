ScriptName FkBase Hidden
{Parent for compiler checks}

Int Property Count Auto
Float Property Speed = 2.5 Auto Hidden
FkBase Property Next Auto
Int[] Property Numbers Auto
String Property Title = "base" AutoReadOnly
Int hidden_value = 4
Int Property Full
	Int Function Get()
		Return hidden_value
	EndFunction
	Function Set(Int aiValue)
		hidden_value = aiValue
	EndFunction
EndProperty

FkBase Function Find(Int aiIndex = 1, Bool abDeep = True) native
Float Function Measure(FkBase akOther, Float afScale = 1.0) native
Function Notify(String asText = "none", Float afTime = 0.5) native
Bool Function Ready() native

Function Work()
	Count = Count + 1
EndFunction
Event OnPing(FkBase akSender)
EndEvent
