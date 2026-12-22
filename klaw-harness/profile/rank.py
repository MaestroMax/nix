import re,collections,sys
samples=open("script.txt",errors="replace").read().split("\n\n")
owned=lambda dso: "/build/src/" in dso
def parse(line):
    m=re.match(r"\s*[0-9a-f]+\s+(.*) \((.*)\)\s*$",line)
    return (m.group(1),m.group(2)) if m else (line.strip(),"?")
#VC: fold compiler/generator fragments into the source-level function they came from
def fold(s):
    if s.startswith("yylex") or "yylex(" in s: return "yylex"
    if "BindingsCursor" in s or "Bindings::iterator" in s: return "nix::Bindings::iterator (k-way merge, all parts)"
    if "BisonParser" in s: return "nix::parser::BisonParser::parse (all parts)"
    if s.startswith("yylex") or s.startswith("yy_") : return "yylex"
    s=re.sub(r"\+0x[0-9a-f]+$","",s)
    return s
self_=collections.Counter(); incl=collections.Counter(); owner=collections.Counter(); n=0
for smp in samples:
    fr=[parse(l) for l in smp.splitlines() if l.strip()]
    if not fr: continue
    n+=1
    if owned(fr[0][1]): self_[fold(fr[0][0])]+=1
    seen=set()
    first=True
    for s,d in fr:
        if owned(d):
            f=fold(s)
            if first: owner[f]+=1; first=False
            seen.add(f)
    for f in seen: incl[f]+=1
print("samples",n,"nix-owned self %.1f%%"%(100*sum(self_.values())/n))
print("%6s %6s %6s  function"%("self%","own+lib%","incl%"))
for f,c in self_.most_common(24): print("%6.2f %6.2f %6.2f  %s"%(100*c/n,100*owner[f]/n,100*incl[f]/n,f[:150]))
print("\n-- by self + non-nix callees"); 
for f,c in owner.most_common(24): print("%6.2f %6.2f %6.2f  %s"%(100*self_[f]/n,100*c/n,100*incl[f]/n,f[:150]))
