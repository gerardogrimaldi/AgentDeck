set -eu
export LC_ALL=C
if [ "$1" = docker ]; then
  cd /sys/fs/cgroup
  read -r quota period < cpu.max
  read -r total < memory.max
  read -r used < memory.current
  case "$total" in max) total=0; used=0;; esac
  case "$quota" in max) quota=0;; esac
  cpu() { awk '$1=="usage_usec" {print $2}' cpu.stat; }
  a=$(cpu)
  t=$(cut -d' ' -f1 /proc/uptime)
  sleep 1
  b=$(cpu)
  u=$(cut -d' ' -f1 /proc/uptime)
  pct=$(awk -v a="$a" -v b="$b" -v dt="$u" -v t="$t" -v q="$quota" -v p="$period" 'BEGIN{if(q>0 && dt>t) print 100*(b-a)*p/(1000000*(dt-t)*q); else print -1}')
else
  cpu() { awk '/^cpu / {printf "%.0f %.0f",$2+$3+$4+$5+$6+$7+$8+$9,$5+$6;exit}' /proc/stat; }
  a=$(cpu)
  sleep 1
  b=$(cpu)
  pct=$(echo "$a $b" | awk '{if($3>$1) print 100*(1-($4-$2)/($3-$1));else print -1}')
  total=$(awk '/^MemTotal:/ {printf "%.0f",$2*1024}' /proc/meminfo)
  used=$(awk '/^MemAvailable:/ {printf "%.0f",'"$total"'-$2*1024}' /proc/meminfo)
fi
disk=$(df -Pk / | awk 'END {printf "%.0f %.0f",$4*1024,$2*1024}')
echo "deck-v1 $pct $used $total $disk"
