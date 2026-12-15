import csv,sys
rows=list(csv.DictReader(open(sys.argv[1])))
if not rows: print("no samples"); sys.exit()
cpu=[int(r['cpu_busy_pct']) for r in rows]; mem=[int(r['mem_used_mb']) for r in rows]; c=[int(r['containers']) for r in rows]
n=len(rows); ncpu=int(sys.argv[2]) if len(sys.argv)>2 else 4
print(f"seconds={n} avg_cpu_busy={sum(cpu)/n:.0f}% cpu_core_seconds={sum(cpu)/100*ncpu:.0f} peak_mem_mb={max(mem)} base_mem_mb={mem[0]} peak_containers={max(c)}")
