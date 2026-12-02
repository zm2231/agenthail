#include "textflag.h"

TEXT libproc_proc_pidinfo_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libproc_proc_pidinfo(SB)
GLOBL	·libproc_proc_pidinfo_trampoline_addr(SB), RODATA, $8
DATA	·libproc_proc_pidinfo_trampoline_addr(SB)/8, $libproc_proc_pidinfo_trampoline<>(SB)

TEXT libproc_proc_pidfdinfo_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libproc_proc_pidfdinfo(SB)
GLOBL	·libproc_proc_pidfdinfo_trampoline_addr(SB), RODATA, $8
DATA	·libproc_proc_pidfdinfo_trampoline_addr(SB)/8, $libproc_proc_pidfdinfo_trampoline<>(SB)

TEXT libc_getsockopt_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libc_getsockopt(SB)
GLOBL	·libc_getsockopt_trampoline_addr(SB), RODATA, $8
DATA	·libc_getsockopt_trampoline_addr(SB)/8, $libc_getsockopt_trampoline<>(SB)

TEXT libc_dlopen_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libc_dlopen(SB)
GLOBL	·libc_dlopen_trampoline_addr(SB), RODATA, $8
DATA	·libc_dlopen_trampoline_addr(SB)/8, $libc_dlopen_trampoline<>(SB)

TEXT libc_dlsym_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libc_dlsym(SB)
GLOBL	·libc_dlsym_trampoline_addr(SB), RODATA, $8
DATA	·libc_dlsym_trampoline_addr(SB)/8, $libc_dlsym_trampoline<>(SB)

TEXT libc_memmove_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libc_memmove(SB)
GLOBL	·libc_memmove_trampoline_addr(SB), RODATA, $8
DATA	·libc_memmove_trampoline_addr(SB)/8, $libc_memmove_trampoline<>(SB)

TEXT libproc_proc_pidpath_trampoline<>(SB),NOSPLIT,$0-0
	JMP	libproc_proc_pidpath(SB)
GLOBL	·libproc_proc_pidpath_trampoline_addr(SB), RODATA, $8
DATA	·libproc_proc_pidpath_trampoline_addr(SB)/8, $libproc_proc_pidpath_trampoline<>(SB)
