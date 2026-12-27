// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Two functions of Emscripten's embind (MIT, the Emscripten authors) that put others together out
// of text, here without that: `pack.py` puts them in place of the originals. They do what
// `craftInvokerFunction` and `__emval_get_method_caller` say of themselves in its source.

function craftInvokerFunction(humanName, argTypes, classType, cppInvokerFunc, cppTargetFunc) {
  const isMethod = argTypes[1] !== null && classType !== null, [ret, own, ...types] = argTypes, needsStack = usesDestructorStack(argTypes);
  return createNamedFunction(humanName, function (...args) {
    const stack = needsStack ? [] : null, wired = isMethod ? [own["toWireType"](stack, this)] : [];
    types.forEach((type, k) => wired.push(type["toWireType"](stack, args[k])));
    const rv = cppInvokerFunc(cppTargetFunc, ...wired);
    if (needsStack) runDestructors(stack);
    else (isMethod ? [own, ...types] : types).forEach((type, k) => { if (type.destructorFunction !== null) type.destructorFunction(wired[k]); });
    return ret.name === "void" ? undefined : ret["fromWireType"](rv);
  });
}
var __emval_get_method_caller = (argCount, argTypes, kind) => {
  const types = emval_lookupTypes(argCount, argTypes), ret = types.shift();
  return emval_addMethodCaller(createNamedFunction(`methodCaller<(${types.map((t) => t.name).join(", ")}) => ${ret.name}>`, (obj, func, destructorsRef, args) => {
    let offset = 0;
    const read = types.map((type) => { const v = type.readValueFromPointer(args + offset); offset += type.argPackAdvance; return v; });
    const rv = kind === 1 ? new func(...read) : kind === 0 ? func.call(obj, ...read) : func.call(...read);
    return ret.isVoid ? undefined : emval_returnValue(ret, destructorsRef, rv);
  }));
};
