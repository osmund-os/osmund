import torch
def swoosh_l_forward(x): return torch.logaddexp(torch.zeros_like(x),x-4.0)-0.08*x-0.035
def swoosh_r_forward(x): return torch.logaddexp(torch.zeros_like(x),x-1.0)-0.08*x-0.313261687
swoosh_l=swoosh_l_forward; swoosh_r=swoosh_r_forward
