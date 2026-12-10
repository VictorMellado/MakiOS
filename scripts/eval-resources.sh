#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Evaluación de los perfiles de recursos (Nivel 3) en «MakiOS en contenedor».
#
# Crea dos VMs (bench-a y bench-b, 4 vCPU cada una) desde la ISO de Alpine y
# mide, durante MEASURE segundos, el tiempo de CPU que recibe cada VM y lo que
# esperan sus vCPUs para conseguir un núcleo (vcpu.N.delay):
#   1) las dos compartiendo el equipo, con 4 bucles de CPU en cada una
#   2) bench-a en modo rendimiento (bench-b se guarda en disco sola), con un
#      bucle por núcleo del equipo
# Al terminar borra las dos VMs.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
API=${MAKID_URL:-http://localhost:7878}
ISO=${EVAL_ISO:-/var/lib/libvirt/isos/alpine-virt-3.25.0-x86_64.iso}
MEASURE=${MEASURE:-20}
H='X-Maki-Request: 1'
J='Content-Type: application/json'
V() { docker exec makios virsh -c qemu:///system "$@"; }
T() { python3 "$ROOT/scripts/vmtype.py" "$@"; }
uuid_of() { curl -s "$API/api/vms" | python3 -c "import sys,json;print([v['uuid'] for v in json.load(sys.stdin) if v['name']=='$1'][0])"; }
policy() { curl -sf -o /dev/null -X PUT -H "$H" -H "$J" -d "$2" "$API/api/vms/$1/resources"; }

# Tiempo de CPU total (ns) y suma de vcpu.N.delay (ns) de una VM.
sample() {
    V domstats "$1" --cpu-total --vcpu 2>/dev/null | awk -F= '
        /cpu.time=/ {t=$2} /vcpu\.[0-9]+\.delay=/ {d+=$2}
        END {printf "%s %s\n", t+0, d+0}'
}

measure() {
    label=$1
    vcpus=$2
    sleep 6 # deja que el motor aplique la política
    set -- $(sample bench-a) $(sample bench-b)
    a0=$1 ad0=$2 b0=$3 bd0=$4
    sleep "$MEASURE"
    set -- $(sample bench-a) $(sample bench-b)
    python3 - "$label" "$vcpus" "$MEASURE" "$a0" "$ad0" "$b0" "$bd0" "$@" <<'PY'
import sys
label, vcpus = sys.argv[1], sys.argv[2]
secs, a0, ad0, b0, bd0, a1, ad1, b1, bd1 = map(float, sys.argv[3:])
cores = lambda d: d / 1e9 / secs
print(f"| {label} | {vcpus} | {cores(a1-a0):.2f} | {cores(ad1-ad0):.2f} | {cores(b1-b0):.2f} | {cores(bd1-bd0):.2f} |")
PY
}

echo ">> Creando bench-a y bench-b"
for n in bench-a bench-b; do
    curl -sf -o /dev/null -X POST -H "$H" -H "$J" "$API/api/vms" \
        -d "{\"name\":\"$n\",\"os\":\"linux\",\"vcpus\":4,\"memory_mib\":512,\"disk_gib\":1,\"iso_path\":\"$ISO\",\"start\":true}"
done
A=$(uuid_of bench-a)
B=$(uuid_of bench-b)
trap 'for u in "$A" "$B"; do curl -s -o /dev/null -X DELETE -H "$H" "$API/api/vms/$u?remove_disks=true"; done' EXIT

burn() { # VM, número de bucles
    sleep 45
    T "$1" 'root\n'
    sleep 2
    T "$1" "for i in \$(seq $2); do (while :; do :; done) & done\n"
}

echo ">> Arrancando Alpine y lanzando 4 bucles de CPU en cada VM"
burn bench-a 4 &
burn bench-b 4
wait

echo
echo "Núcleos de CPU por VM (1.00 = un núcleo entero) y espera de sus vCPUs por un núcleo libre, ${MEASURE} s:"
echo
echo "| Configuración | bench-a vCPU | bench-a CPU | bench-a espera | bench-b CPU | bench-b espera |"
echo "|---|---|---|---|---|---|"
measure "Compartiendo el equipo" 4

echo ">> bench-a en modo rendimiento (se apaga y vuelve a arrancar)" >&2
curl -sf -o /dev/null -X POST -H "$H" "$API/api/vms/$A/actions/destroy"
policy "$A" '{"profile":"static","performance":true}'
curl -sf -o /dev/null -X POST -H "$H" "$API/api/vms/$A/actions/start"
NCPU=$(V vcpucount bench-a --live --active)
burn bench-a "$NCPU"
measure "bench-a en modo rendimiento (bench-b guardada)" "$NCPU"
curl -sf -o /dev/null -X POST -H "$H" "$API/api/vms/$A/actions/destroy"
