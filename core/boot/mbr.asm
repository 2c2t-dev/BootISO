; Boot code of the key (legacy BIOS). Loads the first sector of the active partition.
bits 16
org 0x600
    cli
    xor ax, ax
    mov ss, ax
    mov sp, 0x7C00
    mov ds, ax
    mov es, ax
    sti
    cld
    mov si, 0x7C00
    mov di, 0x600
    mov cx, 256
    rep movsw
    jmp 0:start
start:
    mov si, 0x7BE
    mov cx, 4
.next:
    test byte [si], 0x80
    jnz .found
    add si, 16
    loop .next
    jmp fail
.found:
    mov eax, [si + 8]
    mov [dap.lba], eax
    push si
    mov si, dap
    mov ah, 0x42
    int 0x13
    pop si
    jc fail
    cmp word [0x7DFE], 0xAA55
    jne fail
    jmp 0:0x7C00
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
align 4
dap:
    db 16, 0
    dw 1, 0x7C00, 0
.lba: dd 0, 0
msg: db "BootISO: this key does not start on this PC", 0
times 440 - ($ - $$) db 0
