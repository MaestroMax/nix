#VC: compile and run the C API reproduction; arguments go to the program
cd "$(dirname "$0")"
cc duplicate_attribute.c -w -o duplicate_attribute $(pkg-config --cflags --libs nix-expr-c nix-store-c nix-util-c) -Wl,-rpath,$S/build/src/libexpr-c:$S/build/src/libstore-c:$S/build/src/libutil-c
