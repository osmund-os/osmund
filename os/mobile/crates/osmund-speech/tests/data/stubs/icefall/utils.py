import torch,contextlib
def make_pad_mask(l,m=0): m=max(m,int(l.max())); return torch.arange(m)[None]>=l[:,None]
def torch_autocast(*a,**k): return contextlib.nullcontext()
add_sos=time_warp=None
