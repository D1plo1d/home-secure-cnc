// SPDX-License-Identifier: AGPL-3.0-or-later

// Made from proto/shop.proto by `cargo run -p hs-wire --example make`: change that, not this.
// proto.js reads and writes messages with it.
export const Role = { ROLE_PRINTS: 0, ROLE_MILLS: 1, ROLE_READS: 2, ROLE_CUTS: 3, ROLE_LISTS: 4 };
export const Release = { 1: ["major", "number"], 2: ["minor", "number"], 3: ["patch", "number"], 4: ["serial", "number"], 5: ["sha", "bytes"], 6: ["pack", "bytes"], 7: ["name", "text"], 8: ["version", "text"], 9: ["role", "number"] };
export const Nothing = {};
export const Machine = { 1: ["device", "bytes"], 2: ["number", "number"] };
export const BeginFile = { 1: ["name", "text"], 2: ["len", "number"], 3: ["only", [Machine]], 4: ["book", "bool"] };
export const FilePiece = { 1: ["file", "number"], 2: ["at", "number"], 3: ["data", "bytes"] };
export const EndFile = { 1: ["file", "number"] };
export const Material = { 1: ["kind", "text"], 2: ["colour", "text"], 3: ["finish", "text"] };
export const Wish = { 1: ["kind", "text"], 2: ["colour", "text"], 3: ["machine", Machine, 1], 4: ["any", [Material]], 5: ["near", "number"], 6: ["asLoaded", "bool"] };
export const OfAssembly = { 1: ["part", "text"], 2: ["count", "number"] };
export const Part = { 1: ["id", "number"], 2: ["name", "text"], 3: ["copies", "number"], 4: ["made", "number"], 5: ["held", "bool"], 6: ["wish", Wish, 1], 7: ["files", ["number"]], 8: ["sets", ["number"]], 9: ["pieces", [OfAssembly]] };
export const Package = { 1: ["id", "number"], 2: ["name", "text"], 3: ["copies", "number"], 4: ["held", "bool"], 5: ["rank", "signed"], 6: ["parts", [Part]], 7: ["book", "number"] };
export const ChangePackage = { 1: ["package", "number"], 2: ["remove", Nothing, 1], 3: ["putBack", Nothing, 1], 4: ["moveTo", "number", 1], 5: ["copies", "number", 1], 6: ["hold", "bool", 1] };
export const ChangePart = { 1: ["package", "number"], 2: ["part", "number"], 3: ["goOn", Nothing, 1], 4: ["copies", "number", 1], 5: ["wish", Wish, 1], 6: ["oneMore", Nothing, 1], 7: ["notBeingMade", Nothing, 1], 8: ["oneMoreFor", "number", 1], 9: ["takeBack", Nothing, 1] };
export const Clear = { 1: ["machine", "number"], 2: ["good", "bool"] };
export const Jog = { 1: ["x", "float"], 2: ["y", "float"], 3: ["z", "float"], 4: ["speed", "float"] };
export const Move = { 1: ["by", "float"], 2: ["speed", "float"] };
export const Heat = { 1: ["which", "number"], 2: ["to", "float"] };
export const OfMotor = { 1: ["motor", "number"], 2: ["by", "float"], 3: ["speed", "float"] };
export const Set = { 1: ["which", "number"], 2: ["to", ["float"]] };
export const LeaveOut = { 1: ["name", "text"], 2: ["out", "bool"] };
export const Command = { 1: ["machine", "number"], 2: ["pause", Nothing, 1], 3: ["resume", Nothing, 1], 4: ["cancel", Nothing, 1], 5: ["stop", Nothing, 1], 6: ["clear", Nothing, 1], 7: ["home", "number", 1], 8: ["jog", Jog, 1], 9: ["extrude", Move, 1], 10: ["heat", Heat, 1], 11: ["fan", "float", 1], 12: ["speed", "float", 1], 13: ["zero", "number", 1], 14: ["touchOff", "float", 1], 15: ["isSetUp", Nothing, 1], 16: ["nudge", OfMotor, 1], 17: ["trim", "float", 1], 18: ["level", Nothing, 1], 19: ["advance", "float", 1], 20: ["turn", OfMotor, 1], 21: ["tune", Heat, 1], 22: ["find", OfMotor, 1], 23: ["frame", Nothing, 1], 24: ["power", "float", 1], 25: ["goOn", Nothing, 1], 26: ["touches", "float", 1], 27: ["here", Nothing, 1], 28: ["letGo", Nothing, 1], 29: ["set", Set, 1], 30: ["leaveOut", LeaveOut, 1], 31: ["say", "text", 1] };
export const Size = { 1: ["full", "float"], 2: ["weight", "float"] };
export const Roll = { 1: ["id", "text"], 2: ["material", Material, 1], 3: ["name", "text"], 4: ["size", Size, 1], 5: ["left", "float", 1], 6: ["told", "bool"] };
export const PutOn = { 1: ["material", Material, 1], 2: ["known", "text", 1], 3: ["new", Roll, 1] };
export const Filament = { 1: ["machine", "number"], 2: ["change", PutOn, 1], 3: ["isLoaded", PutOn, 1], 4: ["done", Nothing, 1], 5: ["takenAway", "bool", 1], 6: ["more", Nothing, 1], 7: ["leaveIt", Nothing, 1], 8: ["resting", "bool", 1], 9: ["swaps", "bool", 1], 10: ["startAnyway", Nothing, 1], 11: ["carryOn", Nothing, 1], 12: ["offSeen", "bool", 1], 13: ["bedRests", "float", 1], 14: ["byHand", "bool", 1], 15: ["go", Nothing, 1], 16: ["films", "bool", 1], 17: ["parks", "float", 1] };
export const ReadFile = { 1: ["file", "number"], 2: ["at", "number"] };
export const ReadPart = { 1: ["name", "text"], 2: ["at", "number"] };
export const SetUp = { 1: ["machine", "number", 1], 2: ["name", "text"], 3: ["model", "text"], 4: ["cura", "text"], 5: ["slicing", "text"], 6: ["settings", "text"] };
export const OfMachine = { 1: ["machine", "number"] };
export const Barcode = { 1: ["code", "number"], 2: ["material", Material, 1], 3: ["size", Size, 1] };
export const PassOn = { 1: ["device", "bytes"], 2: ["request", "bytes"] };
export const Ticket = { 1: ["number", "number"] };
export const OfferSlicer = { 1: ["release", "bytes"], 2: ["signature", "bytes"], 3: ["approved", "bool"] };
export const GiveSlicer = { 1: ["at", "number"], 2: ["data", "bytes"] };
export const OfRoll = { 1: ["id", "text"], 2: ["left", "float", 1] };
export const Label = { 1: ["width", "number"], 2: ["height", "number"] };
export const Through = { 1: ["camera", "bytes"], 2: ["name", "text"] };
export const Request = { 1: ["look", Nothing, 1], 2: ["beginFile", BeginFile, 1], 3: ["filePiece", FilePiece, 1], 4: ["endFile", EndFile, 1], 5: ["add", Package, 1], 6: ["changePackage", ChangePackage, 1], 7: ["changePart", ChangePart, 1], 8: ["clear", Clear, 1], 9: ["command", Command, 1], 10: ["filament", Filament, 1], 11: ["readFile", ReadFile, 1], 12: ["readPart", ReadPart, 1], 13: ["forgetAway", Nothing, 1], 14: ["setUp", SetUp, 1], 15: ["takeAway", OfMachine, 1], 16: ["settings", OfMachine, 1], 17: ["barcode", Barcode, 1], 18: ["passOn", PassOn, 1], 19: ["answerOf", Ticket, 1], 20: ["offerSlicer", OfferSlicer, 1], 21: ["giveSlicer", GiveSlicer, 1], 22: ["rolls", Nothing, 1], 23: ["forgetRoll", OfRoll, 1], 24: ["rollLeft", OfRoll, 1], 25: ["label", Label, 1], 26: ["lockScreen", "bool", 1], 27: ["lapses", Nothing, 1], 28: ["forgetLapse", "number", 1], 29: ["forgetLapsesOf", "bytes", 1], 30: ["fetchLapse", "number", 1], 31: ["lookThrough", Through, 1], 32: ["fetchFile", "number", 1], 33: ["getSlicer", "number", 1] };
export const Piece = { 1: ["data", "bytes"], 2: ["size", "number"] };
export const Wrong = { 1: ["section", "text"], 2: ["key", "text"], 3: ["why", "text"] };
export const Answer = { 1: ["done", Nothing, 1], 2: ["refused", "text", 1], 3: ["notUnderstood", Nothing, 1], 4: ["number", "number", 1], 5: ["text", "text", 1], 6: ["json", "text", 1], 7: ["piece", Piece, 1], 8: ["wrong", Wrong, 1], 9: ["passedOn", "bytes", 1] };
