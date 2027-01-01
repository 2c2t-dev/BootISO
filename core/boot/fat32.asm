; Boot code of the FAT32 partition (legacy BIOS). The loader of Windows (BOOTMGR, or NTLDR before
; Vista) is stored in one piece, and its place is known when the key is built: it is written below
; by fat32.rs, nothing to look for. Both loaders expect to be at 2000:0000, with the boot drive in DL and this sector at 0:7C00.
bits 16
org 0x7C00 + 90
    cli
    xor ax, ax
    mov ss, ax
    mov sp, 0x7C00
    mov ds, ax
    sti
    mov [drive], dl
    mov cx, [count]
    jcxz fail
.next:
    mov ax, 64
    cmp cx, ax
    jae .read
    mov ax, cx
.read:
    mov [dap.count], ax
    sub cx, ax
    push ax
    mov si, dap
    mov ah, 0x42
    mov dl, [drive]
    int 0x13
    pop ax
    jc fail
    movzx eax, ax
    add [dap.lba], eax
    shl ax, 5
    add [dap.segment], ax
    test cx, cx
    jnz .next
    mov dl, [drive]
    jmp 0x2000:0
fail:
    mov si, msg
.print:
    lodsb
    test al, al
    jz .halt
    mov ah, 0x0E
    mov bx, 7
    int 0x10
    jmp .print
.halt:
    hlt
    jmp .halt
msg: db "BootISO: this key only starts in UEFI mode", 0
drive: db 0
times 400 - ($ - $$) db 0
; Filled in by fat32.rs, at LOADER_LBA and LOADER_COUNT.
dap:
    db 16, 0
.count: dw 0
    dw 0
.segment: dw 0x2000
.lba: dd 0, 0
count: dw 0
