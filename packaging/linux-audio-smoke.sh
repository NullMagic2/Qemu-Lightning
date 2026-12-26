#!/bin/bash
set -eu
# Use only a temporary BIOS disk and WAV output. No host playback or guest disk.
qemu=$(realpath -e "${1:?Pass the path to qemu-system-x86_64}")
data=$(realpath -e "${2:-$(dirname "$qemu")/../share/qemu}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
cat > audio.s <<'ASM'
.code16
.global _start
_start:
  cli
  xor %ax,%ax
  mov %ax,%ss
  mov $0x7c00,%sp
  sti
  mov $0xb6,%al
  out %al,$0x43
  mov $2712,%ax
  out %al,$0x42
  mov %ah,%al
  out %al,$0x42
  in $0x61,%al
  or $3,%al
  out %al,$0x61
  mov $0x8600,%ax
  mov $6,%cx
  mov $0x9000,%dx
  int $0x15
  in $0x61,%al
  and $0xfc,%al
  out %al,$0x61
  mov $0x604,%dx
  mov $0x2000,%ax
  outw %ax,%dx
  hlt
.org 510
.word 0xaa55
ASM
as --32 audio.s -o audio.o
ld -m elf_i386 --oformat binary -Ttext 0x7c00 -o audio.raw audio.o
truncate -s 4194304 audio.raw
for n in 100 50 0;do
 QEMU_LIGHTNING_VOLUME=$n timeout 10 "$qemu" -L "$data" -machine q35,accel=tcg,pcspk-audiodev=sound -display none -no-reboot -nodefaults -nic none -m 64 -serial none -monitor none -drive file=audio.raw,format=raw -audiodev wav,id=sound,path=out$n.wav
done
python3 - <<'PY'
import array
peak=[]
for n in (100,50,0):
 with open('out%d.wav'%n,'rb') as f:
  header=f.read(44)
  assert header[8:12]==b'WAVE' and header[34]==16
  samples=array.array('h',f.read())
  print(n,len(samples),min(samples),max(samples))
  peak.append(max(samples))
assert peak[0] > 0 and abs(peak[1]-peak[0]/2)<2 and peak[2]==0
PY
