Scriptname FkScope extends FkScopeBase
; Совпадение имён и переменные до объявления: как это понимает компилятор Creation Kit.

Int Property Own Auto Hidden
Int full

Int Function LocalOverInherited(Int a)
  Int auto1
  auto1 = a
  auto1 += 1
  Return auto1
EndFunction

Int Function LocalWithValue(Int a)
  Int auto1 = a
  Return auto1
EndFunction

Int Function LocalOverFixed(Int a)
  Int fixed = a
  Return fixed
EndFunction

Int Function ParamOverInherited(Int auto1)
  Return auto1 + 1
EndFunction

Int Function ParamOverOwn(Int own)
  own = own + 1
  Return own
EndFunction

Int Function VariableOverInherited(Int a)
  full = a
  Return full
EndFunction

Int Function GlobalParam(Int auto1, Int own) Global
  Return auto1 + own
EndFunction

Int Function GlobalLocal(Int a) Global
  Int auto1 = a
  Return auto1
EndFunction

Int Function EarlyInLoop(Int a)
  Int r = 0
  While a > 0
    r = b
    Int b = a
    a -= 1
  EndWhile
  Return r
EndFunction

Int Function EarlyInInner(Int a)
  Int r = 0
  If a > 0
    r = b
  EndIf
  Int b = a
  Return r + b
EndFunction

Int Function EarlyWrite(Int a)
  r = a
  Int r
  Return r
EndFunction

Int Function OwnValue(Int a)
  Int b = b + 1
  Return b
EndFunction

Int Function InnerThenOuter(Int a)
  If a > 0
    Int b = 2
    a = b
  EndIf
  Int b = a
  Return b
EndFunction

Int Function EarlyOuterThenInner(Int a)
  Int r = 0
  If a > 0
    r = b
  EndIf
  If a > 1
    Int b = 5
    r = b
  EndIf
  Int b = a
  Return r + b
EndFunction

Int Function EarlyInAssignment(Int a)
  Int[] v = new Int[3]
  v[b] = c
  Int b = 1
  Int c = 2
  Return v[b] + c
EndFunction
