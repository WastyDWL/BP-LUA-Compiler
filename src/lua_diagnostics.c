#include "lua.h"
#include "lstate.h"
#include "lobject.h"
#include "lopcodes.h"
#include "ldebug.h"
#include <string.h>
/* Read only the prototypes emitted by the trusted, bundled Lua parser.
   No script execution, no stack mutations, no user functions called. */
typedef int (*studio_global_callback)(void*, const char*, size_t, int, int);
static int env_at(const Proto *p, int index) {
    if(index < 0 || index >= p->sizeupvalues || !p->upvalues[index].name) return 0;
    TString *s = p->upvalues[index].name;
    return tsslen(s) == 4 && memcmp(getstr(s), "_ENV", 4) == 0;
}
static int inspect_proto(const Proto *p, studio_global_callback callback, void *ctx, int depth) {
    if(!p || depth > 256) return 1;
    for(int pc=0; pc<p->sizecode; ++pc) {
        Instruction i=p->code[pc]; int idx=-1, write=0;
        if(GET_OPCODE(i)==OP_GETTABUP && env_at(p,GETARG_B(i))) idx=GETARG_C(i);
        else if(GET_OPCODE(i)==OP_SETTABUP && env_at(p,GETARG_A(i))) {idx=GETARG_B(i);write=1;}
        if(idx>=0 && idx<p->sizek && ttisstring(&p->k[idx])) {
            TString *name=tsvalue(&p->k[idx]);
            if(callback(ctx,getstr(name),tsslen(name),luaG_getfuncline(p,pc),write)) return 1;
        }
    }
    for(int j=0;j<p->sizep;++j) if(inspect_proto(p->p[j],callback,ctx,depth+1)) return 1;
    return 0;
}
int studio_inspect_globals(lua_State *L, studio_global_callback callback, void *ctx) {
    if(!L || !callback || lua_gettop(L)<1) return 1;
    TValue *o=s2v(L->top.p-1);
    if(!isLfunction(o)) return 1;
    return inspect_proto(getproto(o),callback,ctx,0);
}
