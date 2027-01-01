import pysam,random
random.seed(7); L=29903
ref=''.join(random.choice('ACGT') for _ in range(L))
open('ref.fa','w').write('>NC_045512.2\n'+'\n'.join(ref[i:i+60] for i in range(0,L,60))+'\n'); pysam.faidx('ref.fa')
h={'HD':{'VN':'1.6','SO':'coordinate'},'SQ':[{'SN':'NC_045512.2','LN':L}]}
pos=sorted(random.randrange(0,L-150) for _ in range(40000))
with pysam.AlignmentFile('reads.bam','wb',header=h) as o:
    for i,p in enumerate(pos):
        a=pysam.AlignedSegment(); s=list(ref[p:p+150])
        if p<=10028<p+150 and i%2: s[10028-p]='T' if ref[10028]!='T' else 'G'
        a.query_name=f'r{i}'; a.query_sequence=''.join(s); a.reference_id=0; a.reference_start=p; a.mapping_quality=60; a.cigar=[(0,150)]; a.flag=16 if i%3==0 else 0
        a.query_qualities=pysam.qualitystring_to_array('I'*150); o.write(a)
pysam.index('reads.bam')
print(pysam.view('-c','reads.bam','NC_045512.2:10001-10100'))
