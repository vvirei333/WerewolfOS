#include <stdio.h>
#include "host_drivers.h"
int main(){
 char info[512]; int n=sk_host_gpu_info(info,sizeof info);
 printf("info n=%d %s\n",n, info);
 uint32_t out=0; int r=sk_host_gpu_clear(0x8041D07Bu,&out);
 printf("clear r=%d out=0x%08x\n",r,out);
 char di[256]; sk_host_driver_info(di,sizeof di); printf("drivers=%s\n",di);
 return 0;
}
