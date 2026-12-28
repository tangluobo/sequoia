// The optional argument points the fixture at a synthetic sysfs.
pub(super) const SCRIPT: &str = r#"
export LC_ALL=C
pci_root=${1:-/sys/bus/pci/devices}
read_value() {
    value=
    if [ -r "$1" ]; then
        IFS= read -r value 2>/dev/null < "$1"
    fi
    printf '%s' "$value"
}

nvidia=
for device in "$pci_root"/*; do
    case "$(read_value "$device/class")" in
        0x03*|0x12*) ;;
        *) continue ;;
    esac
    address=${device##*/}
    vendor=$(read_value "$device/vendor")
    total=
    used=
    case "$vendor" in
        0x10de)
            nvidia=1
            printf 'NVIDIA\t%s\n' "$address"
            continue
            ;;
        0x1002)
            # amdgpu exposes these on discrete chips. VRAM counters can
            # also exist on APUs with a reserved portion of system RAM.
            if [ ! -f "$device/board_info" ] &&
                [ ! -f "$device/pcie_bw" ] &&
                [ ! -f "$device/mem_busy_percent" ]; then
                continue
            fi
            name=$(read_value "$device/product_name")
            name=${name:-AMD GPU ($(read_value "$device/device"))}
            total=$(read_value "$device/mem_info_vram_total")
            used=$(read_value "$device/mem_info_vram_used")
            ;;
        0x8086)
            # i915 and xe publish device-local memory on discrete devices.
            total=$(read_value "$device/lmem_total_bytes")
            case "$total" in
                ''|*[!0-9]*) total=0 ;;
            esac
            if [ "$total" -eq 0 ]; then
                for path in "$device"/tile*/physical_vram_size_bytes; do
                    bytes=$(read_value "$path")
                    case "$bytes" in
                        ''|*[!0-9]*) continue ;;
                    esac
                    total=$((total + bytes))
                done
            fi
            [ "$total" -gt 0 ] || continue
            name="Intel GPU ($(read_value "$device/device"))"
            ;;
        *) continue ;;
    esac
    temperature=
    for sensor in "$device"/hwmon/hwmon*/temp1_input; do
        temperature=$(read_value "$sensor")
        [ -z "$temperature" ] || break
    done
    name=$(printf '%s' "$name" | tr '\t\r\n' '   ')
    printf 'DRM\t%s\t%s\t%s\t%s\t%s\t%s\n' "$address" "$name" \
        "$(read_value "$device/gpu_busy_percent")" "$used" "$total" "$temperature"
done

if [ -n "$nvidia" ] && command -v nvidia-smi >/dev/null 2>&1 &&
    command -v timeout >/dev/null 2>&1; then
    timeout -k 1 2 nvidia-smi \
        --query-gpu=pci.bus_id,name,utilization.gpu,memory.used,memory.total,temperature.gpu \
        --format=csv,noheader,nounits 2>/dev/null |
        while IFS= read -r row; do printf 'SMI\t%s\n' "$row"; done
fi
"#;
