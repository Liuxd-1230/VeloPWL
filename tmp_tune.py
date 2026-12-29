import numpy as np, math
G0=12.19; f0=1585.0; q=6.1; w0=2*np.pi*f0
def G(f):
    s=1j*2*np.pi*f
    return G0/(1+s/(q*w0)+(s/w0)**2)
def evalu(Kp,Ki):
    # loop L=C*G ; C=Kp+Ki/s
    fs=np.logspace(1,5,2000); L=np.array([G(f)*(Kp+Ki/(1j*2*np.pi*f)) for f in fs])
    mag=20*np.log10(np.abs(L)); ph=np.unwrap(np.angle(L))*180/np.pi
    # find first 0 crossing from pos to neg
    for i in range(len(fs)-1):
      if mag[i]>=0 and mag[i+1]<0:
        t=-mag[i]/(mag[i+1]-mag[i]); f=10**(math.log10(fs[i])+t*(math.log10(fs[i+1])-math.log10(fs[i])))
        p=ph[i]+t*(ph[i+1]-ph[i]); return f,p+180, np.max(mag)
    return None
for Kp,Ki in [(0.08,250),(0.05,100),(0.03,50),(0.02,100),(0.1,500),(0.05,300),(0.02,30),(0.1,100)]:
  print(Kp,Ki,evalu(Kp,Ki))
